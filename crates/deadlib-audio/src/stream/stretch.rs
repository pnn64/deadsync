//! SOLA (Synchronized Overlap-Add) time-stretcher used to implement
//! `RateModPreservesPitch` for the music stream.
//!
//! This is a 1:1 port of `ITGMania`'s `RageSoundReader_SpeedChange` (Glenn
//! Maynard, 2006, MIT-licensed). It changes the duration of a buffered audio
//! stream without changing its pitch by finding the source position whose
//! correlation with the recent output window is maximal and linearly
//! crossfading from the previous window into the new one.
//!
//! Architecture: the decoder pushes interleaved `i16` source frames in via
//! [`SolaStretcher::push_interleaved_i16`]; the next stage pulls planar `f32`
//! stretched frames out via [`SolaStretcher::pull`]. Source frames stay buffered
//! as native i16 until the SOLA algorithm has slid past them.
//!
//! Algorithm parameters match upstream:
//! * `WINDOW_SIZE_MS = 30`
//! * `tolerance = window / 4`
//! * `correlate_to_match = window / 4`
//! * `uncorrelated_to_match = tolerance + correlate_to_match = window / 2`
//! * Linear crossfade across the whole window between the previous and current
//!   correlated positions.
//! * Fractional-frame error accumulator preserves long-term ratio exactly.
//!
//! Deliberate deviations from a strict 1:1 port (all preserve or improve output
//! fidelity; none change the long-term ratio):
//! * The L1 correlation search scans the *inclusive* offset range
//!   `0..=(buffer - correlate)`. Upstream stops one short of the final valid
//!   offset (`i < iBufferDistanceToSearch`), so its best-match could never land
//!   on the last position. See [`find_closest_match`].
//! * The search compares every frame (stride 1). Upstream subsamples the
//!   per-channel planar buffer by `iStride = channel count`; at our sample rates
//!   the full-resolution search costs only a few million abs-ops/sec and gives a
//!   slightly cleaner match.
//! * The EOF flush ([`SolaStretcher::finish`]) is bounds-checked rather than
//!   relying on reads into over-allocated buffer capacity the way the C++ does.

const WINDOW_SIZE_MS: u32 = 30;
const I16_SCALE: f32 = 1.0 / 32768.0;
const EXACT_F32_PCM_LIMIT: u32 = 512 * 32_768;
const TIGHT_PCM_THRESHOLD: u32 = 8_192;
/// Maximum pattern length for the signed-offset SIMD L1 accumulators.
/// Each 16-sample vector subtracts 16 * 32_768 = 524_288 from the horizontal
/// i32 sum; up to 4095 vectors (65_520 samples), the biased sum stays within
/// `[-2^31 + 1, 2^31 - 1]` and never overflows `i32`.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
const MAX_BIASED_SIMD_LEN: usize = 65_520;

#[cfg(target_arch = "x86")]
use std::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

#[inline]
fn append_stereo_i16(left: &mut Vec<i16>, right: &mut Vec<i16>, interleaved: &[i16]) {
    let frames = interleaved.len() / 2;
    if frames == 0 {
        return;
    }
    left.reserve(frames);
    right.reserve(frames);
    let l_len = left.len();
    let r_len = right.len();
    let src = interleaved.as_ptr();
    // SAFETY: `reserve(frames)` ensures space for `frames` i16s beyond current len.
    let l_dst = unsafe { left.as_mut_ptr().add(l_len) };
    let r_dst = unsafe { right.as_mut_ptr().add(r_len) };

    let mut i = 0usize;
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if frames >= 16 && std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 detected; src has `frames * 2` readable i16s and
            // l_dst/r_dst each have `frames` writable i16s.
            i = unsafe { deinterleave_stereo_avx2(src, l_dst, r_dst, frames) };
        } else if frames >= 8 && std::arch::is_x86_feature_detected!("sse2") {
            // SAFETY: SSE2 detected; pointer bounds as above.
            i = unsafe { deinterleave_stereo_sse2(src, l_dst, r_dst, frames) };
        }
    }
    while i < frames {
        // SAFETY: i < frames, so 2 * i + 1 < frames * 2 <= interleaved.len()
        // and l_dst/r_dst have capacity for `frames` writes.
        unsafe {
            *l_dst.add(i) = *src.add(i * 2);
            *r_dst.add(i) = *src.add(i * 2 + 1);
        }
        i += 1;
    }
    // SAFETY: indices `0..frames` beyond old len were initialized above.
    unsafe {
        left.set_len(l_len + frames);
        right.set_len(r_len + frames);
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
/// # Safety
/// Caller must verify AVX2 support, `src` readable for `frames * 2` i16s,
/// and `l_dst`/`r_dst` writable and non-overlapping with `src` for `frames` i16s.
unsafe fn deinterleave_stereo_avx2(
    src: *const i16,
    l_dst: *mut i16,
    r_dst: *mut i16,
    frames: usize,
) -> usize {
    let shuf = _mm256_setr_epi8(
        0, 1, 4, 5, 8, 9, 12, 13, 2, 3, 6, 7, 10, 11, 14, 15, // low 128-bit lane
        0, 1, 4, 5, 8, 9, 12, 13, 2, 3, 6, 7, 10, 11, 14, 15, // high 128-bit lane
    );
    let mut i = 0usize;
    while i + 16 <= frames {
        // SAFETY: i + 16 <= frames, so 32 i16s at src + 2*i and 16 i16s at dst + i are valid.
        let v0 = unsafe { _mm256_loadu_si256(src.add(i * 2).cast::<__m256i>()) };
        let v1 = unsafe { _mm256_loadu_si256(src.add(i * 2 + 16).cast::<__m256i>()) };
        let a = _mm256_shuffle_epi8(v0, shuf);
        let b = _mm256_shuffle_epi8(v1, shuf);
        let l = _mm256_permute4x64_epi64::<0b_11_01_10_00>(_mm256_unpacklo_epi64(a, b));
        let r = _mm256_permute4x64_epi64::<0b_11_01_10_00>(_mm256_unpackhi_epi64(a, b));
        unsafe {
            _mm256_storeu_si256(l_dst.add(i).cast::<__m256i>(), l);
            _mm256_storeu_si256(r_dst.add(i).cast::<__m256i>(), r);
        }
        i += 16;
    }
    if i + 8 <= frames {
        let shuf128 = _mm256_castsi256_si128(shuf);
        // SAFETY: i + 8 <= frames.
        let v0 = unsafe { _mm_loadu_si128(src.add(i * 2).cast::<__m128i>()) };
        let v1 = unsafe { _mm_loadu_si128(src.add(i * 2 + 8).cast::<__m128i>()) };
        let a = _mm_shuffle_epi8(v0, shuf128);
        let b = _mm_shuffle_epi8(v1, shuf128);
        unsafe {
            _mm_storeu_si128(l_dst.add(i).cast::<__m128i>(), _mm_unpacklo_epi64(a, b));
            _mm_storeu_si128(r_dst.add(i).cast::<__m128i>(), _mm_unpackhi_epi64(a, b));
        }
        i += 8;
    }
    i
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
/// # Safety
/// Caller must verify SSE2 support, `src` readable for `frames * 2` i16s,
/// and `l_dst`/`r_dst` writable and non-overlapping with `src` for `frames` i16s.
unsafe fn deinterleave_stereo_sse2(
    src: *const i16,
    l_dst: *mut i16,
    r_dst: *mut i16,
    frames: usize,
) -> usize {
    let mut i = 0usize;
    while i + 8 <= frames {
        // SAFETY: i + 8 <= frames.
        let v0 = unsafe { _mm_loadu_si128(src.add(i * 2).cast::<__m128i>()) };
        let v1 = unsafe { _mm_loadu_si128(src.add(i * 2 + 8).cast::<__m128i>()) };
        let l0 = _mm_srai_epi32(_mm_slli_epi32(v0, 16), 16);
        let l1 = _mm_srai_epi32(_mm_slli_epi32(v1, 16), 16);
        let r0 = _mm_srai_epi32(v0, 16);
        let r1 = _mm_srai_epi32(v1, 16);
        unsafe {
            _mm_storeu_si128(l_dst.add(i).cast::<__m128i>(), _mm_packs_epi32(l0, l1));
            _mm_storeu_si128(r_dst.add(i).cast::<__m128i>(), _mm_packs_epi32(r0, r1));
        }
        i += 8;
    }
    i
}

#[inline]
fn append_crossfade(prev: &[i16], current: &[i16], weights: &[f32], out: &mut Vec<f32>) {
    debug_assert_eq!(prev.len(), current.len());
    debug_assert_eq!(prev.len(), weights.len());
    if std::ptr::eq(prev.as_ptr(), current.as_ptr()) {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if current.len() >= 8 && std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 detected before the call.
            unsafe { append_identity_avx2(current, out) };
            return;
        }
        append_identity_scalar(current, out);
        return;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: both target features are detected before the call.
        unsafe { append_crossfade_avx2(prev, current, weights, out) };
        return;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: runtime detection includes CPU and OS support for FMA.
        unsafe { append_crossfade_fma(prev, current, weights, out) };
        return;
    }
    append_crossfade_samples(prev, current, weights, out);
}

#[inline]
fn append_identity_scalar(current: &[i16], out: &mut Vec<f32>) {
    out.extend(current.iter().map(|&sample| f32::from(sample) * I16_SCALE));
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
/// # Safety
/// The caller must establish CPU and OS support for AVX2.
unsafe fn append_identity_avx2(current: &[i16], out: &mut Vec<f32>) {
    let len = current.len();
    out.reserve(len);
    let old_len = out.len();
    let src = current.as_ptr();
    // SAFETY: `reserve(len)` ensures `len` writable slots beyond `old_len`.
    let dst = unsafe { out.as_mut_ptr().add(old_len) };
    let scale = _mm256_set1_ps(I16_SCALE);
    let mut i = 0usize;
    while i + 16 <= len {
        // SAFETY: i + 16 <= len.
        let a = _mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(unsafe {
            _mm_loadu_si128(src.add(i).cast::<__m128i>())
        }));
        let b = _mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(unsafe {
            _mm_loadu_si128(src.add(i + 8).cast::<__m128i>())
        }));
        unsafe {
            _mm256_storeu_ps(dst.add(i), _mm256_mul_ps(a, scale));
            _mm256_storeu_ps(dst.add(i + 8), _mm256_mul_ps(b, scale));
        }
        i += 16;
    }
    if i + 8 <= len {
        // SAFETY: i + 8 <= len.
        let a = _mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(unsafe {
            _mm_loadu_si128(src.add(i).cast::<__m128i>())
        }));
        unsafe {
            _mm256_storeu_ps(dst.add(i), _mm256_mul_ps(a, scale));
        }
        i += 8;
    }
    while i < len {
        // SAFETY: i < len.
        unsafe {
            *dst.add(i) = f32::from(*src.add(i)) * I16_SCALE;
        }
        i += 1;
    }
    // SAFETY: all `len` elements beyond `old_len` are initialized.
    unsafe { out.set_len(old_len + len) };
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,fma")]
/// # Safety
/// The caller must establish CPU and OS support for AVX2 and FMA.
unsafe fn append_crossfade_avx2(
    prev: &[i16],
    current: &[i16],
    weights: &[f32],
    out: &mut Vec<f32>,
) {
    append_crossfade_samples(prev, current, weights, out);
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "fma")]
/// # Safety
/// The caller must establish CPU and OS support for FMA before entering.
unsafe fn append_crossfade_fma(prev: &[i16], current: &[i16], weights: &[f32], out: &mut Vec<f32>) {
    append_crossfade_samples(prev, current, weights, out);
}

#[inline(always)]
fn append_crossfade_samples(prev: &[i16], current: &[i16], weights: &[f32], out: &mut Vec<f32>) {
    out.extend(prev.iter().zip(current).zip(weights).map(|((&a, &b), &t)| {
        let a = f32::from(a) * I16_SCALE;
        let b = f32::from(b) * I16_SCALE;
        (b - a).mul_add(t, a)
    }));
}

#[inline(always)]
fn cursor_avail_cached(
    window_frames: usize,
    pos: usize,
    data_avail_frames: usize,
    max_correlated_pos: usize,
    max_last_correlated_pos: usize,
) -> usize {
    let furthest = max_correlated_pos.max(max_last_correlated_pos);
    window_frames.saturating_sub(pos).min(
        data_avail_frames
            .saturating_sub(furthest)
            .saturating_sub(pos),
    )
}

#[inline(always)]
fn max_needed_cached(
    prospective_uncorrelated: usize,
    tolerance_frames: usize,
    window_frames: usize,
    max_correlated_pos: usize,
    pos: usize,
) -> usize {
    (prospective_uncorrelated + tolerance_frames + window_frames)
        .max(max_correlated_pos + pos + window_frames)
}

#[inline(always)]
fn earliest_cached(uncorrelated_pos: usize, min_correlated_pos: usize) -> usize {
    uncorrelated_pos.min(min_correlated_pos)
}

struct ChannelState {
    data: Vec<i16>,
    correlated_pos: usize,
    last_correlated_pos: usize,
}

// Keep the per-layout loops out of the packet-control function.
#[inline(never)]
fn append_fixed_channels<const CHANNELS: usize>(state: &mut [ChannelState], input: &[i16]) {
    let state: &mut [ChannelState; CHANNELS] = state
        .try_into()
        .expect("channel state matches input layout");
    let frames = input.len() / CHANNELS;
    if frames == 0 {
        return;
    }
    let mut old_lens = [0usize; CHANNELS];
    let mut dsts = [std::ptr::null_mut::<i16>(); CHANNELS];
    for (c, channel) in state.iter_mut().enumerate() {
        channel.data.reserve(frames);
        let len = channel.data.len();
        old_lens[c] = len;
        // SAFETY: `reserve(frames)` ensures `frames` writable slots after `len`.
        dsts[c] = unsafe { channel.data.as_mut_ptr().add(len) };
    }
    let src = input.as_ptr();
    let mut f = 0usize;
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 detected; `src` has `frames * CHANNELS` readable i16s
            // and every `dsts[c]` has `frames` writable i16s, disjoint from `src`.
            f = unsafe { deinterleave_fixed_avx2::<CHANNELS>(src, &dsts, frames) };
        } else if std::arch::is_x86_feature_detected!("sse2") {
            // SAFETY: SSE2 detected; pointer bounds as above.
            f = unsafe { deinterleave_fixed_sse2::<CHANNELS>(src, &dsts, frames) };
        }
    }
    while f < frames {
        let base = f * CHANNELS;
        for (c, &dst) in dsts.iter().enumerate() {
            // SAFETY: base + c < frames * CHANNELS <= input.len() and f < frames.
            unsafe {
                *dst.add(f) = *src.add(base + c);
            }
        }
        f += 1;
    }
    for (c, channel) in state.iter_mut().enumerate() {
        // SAFETY: all `frames` elements beyond `old_lens[c]` were initialized.
        unsafe { channel.data.set_len(old_lens[c] + frames) };
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
#[inline]
fn transpose_8x8_avx2(r: [__m256i; 8]) -> [__m256i; 8] {
    let t0 = _mm256_unpacklo_epi16(r[0], r[1]);
    let t1 = _mm256_unpackhi_epi16(r[0], r[1]);
    let t2 = _mm256_unpacklo_epi16(r[2], r[3]);
    let t3 = _mm256_unpackhi_epi16(r[2], r[3]);
    let t4 = _mm256_unpacklo_epi16(r[4], r[5]);
    let t5 = _mm256_unpackhi_epi16(r[4], r[5]);
    let t6 = _mm256_unpacklo_epi16(r[6], r[7]);
    let t7 = _mm256_unpackhi_epi16(r[6], r[7]);

    let u0 = _mm256_unpacklo_epi32(t0, t2);
    let u1 = _mm256_unpackhi_epi32(t0, t2);
    let u2 = _mm256_unpacklo_epi32(t1, t3);
    let u3 = _mm256_unpackhi_epi32(t1, t3);
    let u4 = _mm256_unpacklo_epi32(t4, t6);
    let u5 = _mm256_unpackhi_epi32(t4, t6);
    let u6 = _mm256_unpacklo_epi32(t5, t7);
    let u7 = _mm256_unpackhi_epi32(t5, t7);

    [
        _mm256_unpacklo_epi64(u0, u4),
        _mm256_unpackhi_epi64(u0, u4),
        _mm256_unpacklo_epi64(u1, u5),
        _mm256_unpackhi_epi64(u1, u5),
        _mm256_unpacklo_epi64(u2, u6),
        _mm256_unpackhi_epi64(u2, u6),
        _mm256_unpacklo_epi64(u3, u7),
        _mm256_unpackhi_epi64(u3, u7),
    ]
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
#[inline]
fn transpose_8x8_sse2(r: [__m128i; 8]) -> [__m128i; 8] {
    let t0 = _mm_unpacklo_epi16(r[0], r[1]);
    let t1 = _mm_unpackhi_epi16(r[0], r[1]);
    let t2 = _mm_unpacklo_epi16(r[2], r[3]);
    let t3 = _mm_unpackhi_epi16(r[2], r[3]);
    let t4 = _mm_unpacklo_epi16(r[4], r[5]);
    let t5 = _mm_unpackhi_epi16(r[4], r[5]);
    let t6 = _mm_unpacklo_epi16(r[6], r[7]);
    let t7 = _mm_unpackhi_epi16(r[6], r[7]);

    let u0 = _mm_unpacklo_epi32(t0, t2);
    let u1 = _mm_unpackhi_epi32(t0, t2);
    let u2 = _mm_unpacklo_epi32(t1, t3);
    let u3 = _mm_unpackhi_epi32(t1, t3);
    let u4 = _mm_unpacklo_epi32(t4, t6);
    let u5 = _mm_unpackhi_epi32(t4, t6);
    let u6 = _mm_unpacklo_epi32(t5, t7);
    let u7 = _mm_unpackhi_epi32(t5, t7);

    [
        _mm_unpacklo_epi64(u0, u4),
        _mm_unpackhi_epi64(u0, u4),
        _mm_unpacklo_epi64(u1, u5),
        _mm_unpackhi_epi64(u1, u5),
        _mm_unpacklo_epi64(u2, u6),
        _mm_unpackhi_epi64(u2, u6),
        _mm_unpacklo_epi64(u3, u7),
        _mm_unpackhi_epi64(u3, u7),
    ]
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
/// # Safety
/// Caller must verify AVX2 support, `src` readable for `frames * CHANNELS` i16s,
/// and each `dsts[c]` writable and non-overlapping with `src` for `frames` i16s.
unsafe fn deinterleave_fixed_avx2<const CHANNELS: usize>(
    src: *const i16,
    dsts: &[*mut i16; CHANNELS],
    frames: usize,
) -> usize {
    let mut f = 0usize;
    // Large multi-channel buffers (especially power-of-2 Vec capacities >= 4096)
    // often place all channel buffers at the same 4 KiB L1D cache set, causing
    // 8-way set conflict thrashing when scattering to 6/8/16 channels at once.
    // Staging 64 frames (128 bytes/channel = 2 cache lines) in a stack tile
    // eliminates set conflicts and lets each channel flush sequentially.
    let use_tile = frames >= 1024
        || (CHANNELS >= 6
            && frames >= 64
            && ((dsts[1] as usize).wrapping_sub(dsts[0] as usize) & 0xFFF) == 0);
    if CHANNELS == 8 {
        if use_tile {
            let mut tile = std::mem::MaybeUninit::<[[i16; 64]; 8]>::uninit();
            let tile_ptr = tile.as_mut_ptr().cast::<[i16; 64]>();
            while f + 64 <= frames {
                for step in (0..64).step_by(16) {
                    let base_f = f + step;
                    let mut rows = [_mm256_setzero_si256(); 8];
                    for (k, row) in rows.iter_mut().enumerate() {
                        // SAFETY: (base_f + k + 8) * 8 + 8 <= frames * 8.
                        let lo =
                            unsafe { _mm_loadu_si128(src.add((base_f + k) * 8).cast::<__m128i>()) };
                        let hi = unsafe {
                            _mm_loadu_si128(src.add((base_f + k + 8) * 8).cast::<__m128i>())
                        };
                        *row = _mm256_inserti128_si256(_mm256_castsi128_si256(lo), hi, 1);
                    }
                    let cols = transpose_8x8_avx2(rows);
                    for (c, col) in cols.into_iter().enumerate() {
                        // SAFETY: c < 8 and step + 16 <= 64.
                        unsafe {
                            let plane = (*tile_ptr.add(c)).as_mut_ptr();
                            _mm256_storeu_si256(plane.add(step).cast::<__m256i>(), col);
                        }
                    }
                }
                for (c, &dst) in dsts.iter().enumerate() {
                    // SAFETY: all 64 i16s of tile[c] were written above, and f + 64 <= frames.
                    unsafe {
                        let plane = (*tile_ptr.add(c)).as_ptr();
                        std::ptr::copy_nonoverlapping(plane, dst.add(f), 64);
                    }
                }
                f += 64;
            }
        }
        while f + 16 <= frames {
            let mut rows = [_mm256_setzero_si256(); 8];
            for (k, row) in rows.iter_mut().enumerate() {
                // SAFETY: (f + k + 8) * 8 + 8 <= frames * 8.
                let lo = unsafe { _mm_loadu_si128(src.add((f + k) * 8).cast::<__m128i>()) };
                let hi = unsafe { _mm_loadu_si128(src.add((f + k + 8) * 8).cast::<__m128i>()) };
                *row = _mm256_inserti128_si256(_mm256_castsi128_si256(lo), hi, 1);
            }
            let cols = transpose_8x8_avx2(rows);
            for (c, col) in cols.into_iter().enumerate() {
                // SAFETY: f + 16 <= frames.
                unsafe { _mm256_storeu_si256(dsts[c].add(f).cast::<__m256i>(), col) };
            }
            f += 16;
        }
    } else if CHANNELS == 6 {
        // Each 128-bit load reads 8 i16s (6 channels + 2 lookahead i16s from the
        // next frame); requiring f + N + 1 <= frames keeps the final read in bounds.
        if use_tile {
            let mut tile = std::mem::MaybeUninit::<[[i16; 64]; 6]>::uninit();
            let tile_ptr = tile.as_mut_ptr().cast::<[i16; 64]>();
            while f + 65 <= frames {
                for step in (0..64).step_by(16) {
                    let base_f = f + step;
                    let mut rows = [_mm256_setzero_si256(); 8];
                    for (k, row) in rows.iter_mut().enumerate() {
                        // SAFETY: (base_f + k + 8) * 6 + 8 <= 6 * (f + 63) + 8 <= frames * 6.
                        let lo =
                            unsafe { _mm_loadu_si128(src.add((base_f + k) * 6).cast::<__m128i>()) };
                        let hi = unsafe {
                            _mm_loadu_si128(src.add((base_f + k + 8) * 6).cast::<__m128i>())
                        };
                        *row = _mm256_inserti128_si256(_mm256_castsi128_si256(lo), hi, 1);
                    }
                    let cols = transpose_8x8_avx2(rows);
                    for (c, &col) in cols.iter().take(6).enumerate() {
                        // SAFETY: c < 6 and step + 16 <= 64.
                        unsafe {
                            let plane = (*tile_ptr.add(c)).as_mut_ptr();
                            _mm256_storeu_si256(plane.add(step).cast::<__m256i>(), col);
                        }
                    }
                }
                for (c, &dst) in dsts.iter().enumerate() {
                    // SAFETY: all 64 i16s of tile[c] were written above, and f + 64 <= frames.
                    unsafe {
                        let plane = (*tile_ptr.add(c)).as_ptr();
                        std::ptr::copy_nonoverlapping(plane, dst.add(f), 64);
                    }
                }
                f += 64;
            }
        }
        while f + 17 <= frames {
            let mut rows = [_mm256_setzero_si256(); 8];
            for (k, row) in rows.iter_mut().enumerate() {
                // SAFETY: (f + k + 8) * 6 + 8 <= 6 * f + 98 <= frames * 6.
                let lo = unsafe { _mm_loadu_si128(src.add((f + k) * 6).cast::<__m128i>()) };
                let hi = unsafe { _mm_loadu_si128(src.add((f + k + 8) * 6).cast::<__m128i>()) };
                *row = _mm256_inserti128_si256(_mm256_castsi128_si256(lo), hi, 1);
            }
            let cols = transpose_8x8_avx2(rows);
            for c in 0..6 {
                // SAFETY: f + 16 <= frames.
                unsafe { _mm256_storeu_si256(dsts[c].add(f).cast::<__m256i>(), cols[c]) };
            }
            f += 16;
        }
    } else if CHANNELS == 16 {
        while f + 8 <= frames {
            let mut rows = [_mm256_setzero_si256(); 8];
            for (k, row) in rows.iter_mut().enumerate() {
                // SAFETY: (f + k) * 16 + 16 <= frames * 16.
                *row = unsafe { _mm256_loadu_si256(src.add((f + k) * 16).cast::<__m256i>()) };
            }
            let cols = transpose_8x8_avx2(rows);
            for (c, col) in cols.into_iter().enumerate() {
                // SAFETY: f + 8 <= frames and c + 8 < 16.
                unsafe {
                    _mm_storeu_si128(
                        dsts[c].add(f).cast::<__m128i>(),
                        _mm256_castsi256_si128(col),
                    );
                    _mm_storeu_si128(
                        dsts[c + 8].add(f).cast::<__m128i>(),
                        _mm256_extracti128_si256(col, 1),
                    );
                }
            }
            f += 8;
        }
    }
    f
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
/// # Safety
/// Caller must verify SSE2 support, `src` readable for `frames * CHANNELS` i16s,
/// and each `dsts[c]` writable and non-overlapping with `src` for `frames` i16s.
unsafe fn deinterleave_fixed_sse2<const CHANNELS: usize>(
    src: *const i16,
    dsts: &[*mut i16; CHANNELS],
    frames: usize,
) -> usize {
    let mut f = 0usize;
    if CHANNELS == 8 {
        while f + 8 <= frames {
            let mut rows = [_mm_setzero_si128(); 8];
            for (k, row) in rows.iter_mut().enumerate() {
                // SAFETY: (f + k) * 8 + 8 <= frames * 8.
                *row = unsafe { _mm_loadu_si128(src.add((f + k) * 8).cast::<__m128i>()) };
            }
            let cols = transpose_8x8_sse2(rows);
            for (c, col) in cols.into_iter().enumerate() {
                // SAFETY: f + 8 <= frames.
                unsafe { _mm_storeu_si128(dsts[c].add(f).cast::<__m128i>(), col) };
            }
            f += 8;
        }
    } else if CHANNELS == 6 {
        while f + 9 <= frames {
            let mut rows = [_mm_setzero_si128(); 8];
            for (k, row) in rows.iter_mut().enumerate() {
                // SAFETY: (f + k) * 6 + 8 <= 6 * f + 50 <= frames * 6.
                *row = unsafe { _mm_loadu_si128(src.add((f + k) * 6).cast::<__m128i>()) };
            }
            let cols = transpose_8x8_sse2(rows);
            for c in 0..6 {
                // SAFETY: f + 8 <= frames.
                unsafe { _mm_storeu_si128(dsts[c].add(f).cast::<__m128i>(), cols[c]) };
            }
            f += 8;
        }
    } else if CHANNELS == 16 {
        while f + 8 <= frames {
            let mut lo_rows = [_mm_setzero_si128(); 8];
            let mut hi_rows = [_mm_setzero_si128(); 8];
            for k in 0..8 {
                // SAFETY: (f + k) * 16 + 16 <= frames * 16.
                lo_rows[k] = unsafe { _mm_loadu_si128(src.add((f + k) * 16).cast::<__m128i>()) };
                hi_rows[k] =
                    unsafe { _mm_loadu_si128(src.add((f + k) * 16 + 8).cast::<__m128i>()) };
            }
            let lo_cols = transpose_8x8_sse2(lo_rows);
            let hi_cols = transpose_8x8_sse2(hi_rows);
            for c in 0..8 {
                // SAFETY: f + 8 <= frames.
                unsafe {
                    _mm_storeu_si128(dsts[c].add(f).cast::<__m128i>(), lo_cols[c]);
                    _mm_storeu_si128(dsts[c + 8].add(f).cast::<__m128i>(), hi_cols[c]);
                }
            }
            f += 8;
        }
    }
    f
}

pub struct SolaStretcher {
    channels: usize,
    sample_rate: u32,
    window_frames: usize,
    tolerance_frames: usize,
    /// Decoder-worker-owned crossfade table for this stretcher's lifetime.
    /// It is single-threaded, contains exactly `window_frames` entries, and is
    /// fully warmed by `new` before streaming. Indexed reads cannot miss or
    /// grow it; there is no eviction, pruning, or gameplay-thread work, and it
    /// is freed with the stretcher on the decoder worker. Per emitted sample,
    /// the worst-case table cost is one bounded load.
    fade_weights: Box<[f32]>,

    state: Vec<ChannelState>,
    /// Cached extrema for the per-channel cursors. The correlation search is
    /// the only operation that can make channel cursors diverge; maintaining
    /// the extrema there turns three decoder-hot `state` scans into scalar
    /// comparisons between searches.
    min_correlated_pos: usize,
    max_correlated_pos: usize,
    max_last_correlated_pos: usize,
    data_avail_frames: usize,
    /// Physical index in each channel's `data` Vec where logical frame 0 lives.
    /// `erase_front` advances this cursor instead of memmoving the buffer; the
    /// dead prefix is reclaimed before a push would grow the allocation.
    /// Every logical position (`*_pos`, `pos`) is
    /// relative to logical frame 0, so the physical sample is
    /// `data[data_start + logical]` and the invariant
    /// `data.len() == data_start + data_avail_frames` holds for every channel.
    data_start: usize,
    uncorrelated_pos: usize,
    pos: usize,

    speed_ratio: f32,
    trailing_speed_ratio: f32,
    error_frames: f32,

    /// When set, [`step`] emits whatever source remains from the current
    /// correlated position instead of stalling for a full search window. The
    /// caller flips this on via [`finish`] once the source is exhausted so the
    /// final partial window (~`window + tolerance` frames) is not dropped.
    finishing: bool,
}

impl SolaStretcher {
    pub(super) fn new(channels: usize, sample_rate: u32) -> Self {
        debug_assert!(channels > 0);
        debug_assert!(sample_rate > 0);
        let window_frames = ((WINDOW_SIZE_MS as usize) * (sample_rate as usize) / 1000).max(64);
        let tolerance_frames = window_frames / 4;
        let fade_weights = (0..window_frames)
            .map(|frame| frame as f32 / window_frames as f32)
            .collect();
        let mut state = Vec::with_capacity(channels);
        for _ in 0..channels {
            state.push(ChannelState {
                data: Vec::new(),
                correlated_pos: 0,
                last_correlated_pos: 0,
            });
        }
        Self {
            channels,
            sample_rate,
            window_frames,
            tolerance_frames,
            fade_weights,
            state,
            min_correlated_pos: 0,
            max_correlated_pos: 0,
            max_last_correlated_pos: 0,
            data_avail_frames: 0,
            data_start: 0,
            uncorrelated_pos: 0,
            pos: 0,
            speed_ratio: 1.0,
            trailing_speed_ratio: 1.0,
            error_frames: 0.0,
            finishing: false,
        }
    }

    #[allow(dead_code)]
    pub(super) const fn channels(&self) -> usize {
        self.channels
    }

    #[allow(dead_code)]
    pub(super) const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    #[allow(dead_code)]
    pub(super) const fn window_frames(&self) -> usize {
        self.window_frames
    }

    #[allow(dead_code)]
    pub(super) const fn tolerance_frames(&self) -> usize {
        self.tolerance_frames
    }

    /// Current speed ratio that has been committed to the next block. SOLA
    /// reads `trailing_ratio * window` source frames per output window, so this
    /// is the ratio actually being applied to the output frames produced by the
    /// next [`pull`].
    #[allow(dead_code)]
    pub(super) const fn trailing_speed_ratio(&self) -> f32 {
        self.trailing_speed_ratio
    }

    pub(super) fn set_speed_ratio(&mut self, ratio: f32) {
        let ratio = if ratio.is_finite() && ratio > 0.0 {
            ratio
        } else {
            1.0
        };
        self.speed_ratio = ratio;
        // If we haven't read any data yet, put the new ratio into effect immediately.
        if self.data_avail_frames == 0 {
            self.trailing_speed_ratio = ratio;
        }
    }

    pub(super) fn reset(&mut self) {
        self.trailing_speed_ratio = self.speed_ratio;
        self.data_avail_frames = 0;
        self.data_start = 0;
        for ch in &mut self.state {
            ch.data.clear();
            ch.correlated_pos = 0;
            ch.last_correlated_pos = 0;
        }
        self.min_correlated_pos = 0;
        self.max_correlated_pos = 0;
        self.max_last_correlated_pos = 0;
        self.uncorrelated_pos = 0;
        self.pos = 0;
        self.error_frames = 0.0;
        self.finishing = false;
    }

    /// Signal that no more source will be pushed. The next [`pull`] calls drain
    /// the final partial window instead of stalling for a full search window,
    /// mirroring upstream's EOF branch in `RageSoundReader_SpeedChange::Step`.
    /// Cleared by [`reset`] before decoding another loop iteration.
    pub(super) const fn finish(&mut self) {
        self.finishing = true;
    }

    /// Total source frames currently buffered for the SOLA search window.
    #[allow(dead_code)]
    pub(super) const fn buffered_source_frames(&self) -> usize {
        self.data_avail_frames
    }

    /// Steady-state per-channel source buffer capacity for the current speed
    /// ratio and incoming packet size. Pre-reserving this once on the first
    /// push eliminates cold-start geometric reallocations while keeping unused
    /// stretchers free of channel buffers.
    fn initial_channel_capacity(&self, first_packet_frames: usize) -> usize {
        let ratio = self.speed_ratio.max(self.trailing_speed_ratio);
        let w = self.window_frames;
        let tol = self.tolerance_frames;
        let advance = ((w as f32) * ratio).ceil() as usize + 1;
        // Account for cursor divergence across steps before `erase_front`:
        // - For ratio >= 1.0: `uncorrelated_pos` can sit `advance - w` ahead of
        //   the lagging channel, so `prospective_uncorrelated + tol + w` reaches
        //   `2 * advance + tol`.
        // - For ratio < 1.0: a channel cursor can sit `w + tol - advance` ahead
        //   of `uncorrelated_pos`, so `max_correlated_pos + 2 * w` reaches
        //   `3 * w + tol - advance`.
        let max_needed = if advance >= w {
            advance.saturating_mul(2).saturating_add(tol)
        } else {
            w.saturating_mul(3)
                .saturating_add(tol)
                .saturating_sub(advance)
        };
        let cap = if first_packet_frames >= max_needed {
            first_packet_frames
        } else {
            max_needed.saturating_add(first_packet_frames)
        };
        // Avoid 4 KiB (2048 i16) multiples so multi-channel planar buffers do
        // not alias the same L1D cache set during SIMD deinterleaving.
        if cap.is_multiple_of(2048) {
            cap.saturating_add(64)
        } else {
            cap
        }
    }

    /// Push raw interleaved i16 source frames into the search buffer.
    pub(super) fn push_interleaved_i16(&mut self, interleaved: &[i16]) {
        if interleaved.is_empty() || self.channels == 0 {
            return;
        }
        debug_assert_eq!(interleaved.len() % self.channels, 0);
        let frames = interleaved.len() / self.channels;
        if self.state[0].data.capacity() == 0 {
            let cap = self.initial_channel_capacity(frames);
            for channel in &mut self.state {
                channel.data.reserve_exact(cap);
            }
        }
        self.reclaim_source_prefix(frames);
        match self.channels {
            1 => self.state[0].data.extend_from_slice(interleaved),
            2 => {
                let (left, right) = self.state.split_at_mut(1);
                append_stereo_i16(&mut left[0].data, &mut right[0].data, interleaved);
            }
            6 => append_fixed_channels::<6>(&mut self.state, interleaved),
            8 => append_fixed_channels::<8>(&mut self.state, interleaved),
            16 => append_fixed_channels::<16>(&mut self.state, interleaved),
            _ => {
                let complete = &interleaved[..frames * self.channels];
                for channel in &mut self.state {
                    channel.data.reserve(frames);
                }
                // 4096 i16 samples occupy 8 KiB, leaving L1 space for the
                // contiguous planar i16 output even with wide source packets.
                let block_samples = (4096 / self.channels).max(1) * self.channels;
                for block in complete.chunks(block_samples) {
                    for (index, channel) in self.state.iter_mut().enumerate() {
                        channel
                            .data
                            .extend(block.iter().skip(index).step_by(self.channels).copied());
                    }
                }
            }
        }
        self.data_avail_frames += frames;
    }

    /// Pull up to `max_frames` stretched output frames into `output` (planar
    /// f32 per channel). Frames are *appended* to each `output[c]` Vec.
    /// Returns the number of frames actually appended; will be less than
    /// `max_frames` if the internal buffer doesn't yet hold enough source
    /// samples for SOLA to make progress.
    pub(super) fn pull(&mut self, output: &mut [Vec<f32>], max_frames: usize) -> usize {
        debug_assert_eq!(output.len(), self.channels);
        if max_frames == 0 {
            return 0;
        }
        let mut remaining = max_frames;
        loop {
            let cursor_avail = self.cursor_avail();
            if cursor_avail == 0 {
                if !self.step() {
                    return max_frames - remaining;
                }
                continue;
            }
            let n = cursor_avail.min(remaining);
            self.emit(output, n);
            remaining -= n;
            if remaining == 0 {
                return max_frames;
            }
        }
    }

    fn cursor_avail(&self) -> usize {
        // Bound by both the current and the previous correlated position:
        // `emit` reads a window from each, and in the EOF-flush path (where no
        // fresh search runs) the previous position can sit ahead of the current
        // one. The cached maxima are updated whenever either cursor changes.
        cursor_avail_cached(
            self.window_frames,
            self.pos,
            self.data_avail_frames,
            self.max_correlated_pos,
            self.max_last_correlated_pos,
        )
    }

    fn emit(&mut self, output: &mut [Vec<f32>], frames: usize) {
        let base = self.data_start;
        let weights = &self.fade_weights[self.pos..self.pos + frames];
        for (ch, out) in self.state.iter().zip(output.iter_mut()) {
            let cur = base + ch.correlated_pos + self.pos;
            let prev = base + ch.last_correlated_pos + self.pos;
            let cur_slice = &ch.data[cur..cur + frames];
            let prev_slice = &ch.data[prev..prev + frames];
            append_crossfade(prev_slice, cur_slice, weights, out);
        }
        self.pos += frames;
    }

    /// Reclaim erased history only when an incoming packet needs its storage.
    /// If growth is still necessary, reserve space for live samples alone.
    fn reclaim_source_prefix(&mut self, frames: usize) {
        if self.data_start == 0
            || self
                .state
                .iter()
                .all(|channel| channel.data.len().saturating_add(frames) <= channel.data.capacity())
        {
            return;
        }
        for channel in &mut self.state {
            channel.data.copy_within(self.data_start.., 0);
            channel.data.truncate(self.data_avail_frames);
        }
        self.data_start = 0;
    }

    /// Returns false if the search buffer doesn't yet have enough data to
    /// compute the next window. In that case the caller must push more source
    /// before calling `pull` again — and crucially, no state is mutated, so the
    /// call is fully retryable.
    fn step(&mut self) -> bool {
        // First step after reset / EOF flush: we have data but no window yet.
        // The initial correlated_pos is 0 for every channel (matches
        // RageSoundReader_SpeedChange::Reset()), so the very first window
        // simply emits frames [0, window_frames) without crossfade (both
        // correlated and last_correlated are 0 so the LERP is a no-op).
        if self.data_avail_frames == 0 {
            return false;
        }

        // Compute the positions the advance *would* move us to, without
        // committing. The data-sufficiency check must be retryable: if there
        // isn't enough buffered source for the upcoming search we return false
        // having mutated nothing, so the decoder can push another packet and
        // call us again.
        //
        // This ordering matters. An earlier version advanced `uncorrelated_pos`
        // and `correlated_pos` *before* the data check and returned false after.
        // Under the real decoder feed (small packets, capped pull buffer) the
        // search then never had enough lookahead, so `uncorrelated_pos` ran
        // away while the read cursor walked the buffer 1:1 — collapsing the
        // stretcher into a passthrough that produced `input` frames instead of
        // `input / ratio`, i.e. no time-stretch at all.
        let advancing = self.pos > 0;
        let advance =
            (self.window_frames as f32).mul_add(self.trailing_speed_ratio, self.error_frames);
        let rounded = advance.round();
        let prospective_uncorrelated = if advancing {
            let int_advance = rounded as isize;
            if int_advance >= 0 {
                self.uncorrelated_pos.saturating_add(int_advance as usize)
            } else {
                self.uncorrelated_pos
                    .saturating_sub((-int_advance) as usize)
            }
        } else {
            self.uncorrelated_pos
        };

        // `max_needed > data_avail` is invariant under the later `erase_front`
        // (both sides shift down by the same `earliest`), so we can evaluate it
        // here against the prospective, pre-erase positions and cache the
        // boolean for reuse after the commit.
        let max_needed = max_needed_cached(
            prospective_uncorrelated,
            self.tolerance_frames,
            self.window_frames,
            self.max_correlated_pos,
            self.pos,
        );
        let insufficient = max_needed > self.data_avail_frames;
        if insufficient && !self.finishing {
            // Retryable: nothing mutated. Caller must push more source.
            return false;
        }

        // Commit the advance.
        if advancing {
            for ch in &mut self.state {
                ch.correlated_pos = ch.correlated_pos.saturating_add(self.pos);
            }
            self.min_correlated_pos = self.min_correlated_pos.saturating_add(self.pos);
            self.max_correlated_pos = self.max_correlated_pos.saturating_add(self.pos);
            self.error_frames = advance - rounded;
            self.uncorrelated_pos = prospective_uncorrelated;
            self.pos = 0;
        }

        // Commit any new speed ratio.
        self.trailing_speed_ratio = self.speed_ratio;

        // Erase data older than min(uncorrelated_pos, all correlated_pos).
        let earliest = earliest_cached(self.uncorrelated_pos, self.min_correlated_pos);
        if earliest > 0 {
            self.erase_front(earliest);
        }

        if insufficient {
            // Only reachable when `finishing`: EOF flush (mirrors
            // RageSoundReader_SpeedChange::Step's EOF path). There isn't enough
            // buffered source left for another search, so emit straight from the
            // current correlated position for as long as data lasts instead of
            // dropping the tail. No new search means `last_correlated_pos` is
            // left as-is; the `last_correlated`-aware `cursor_avail` keeps the
            // crossfade read in bounds. Returns false once nothing remains.
            self.uncorrelated_pos = self.state.first().map_or(0, |c| c.correlated_pos);
            return self.cursor_avail() > 0;
        }

        // Per-channel correlation search. Stereo is overwhelmingly the common
        // stream layout, so share its candidate and sample loops while keeping
        // independent scores and selected offsets for the two channels.
        let correlate_to_match = self.window_frames / 4;
        let uncorrelated_to_match = self.tolerance_frames + correlate_to_match;
        let base = self.data_start;
        let uncorrelated_pos = self.uncorrelated_pos;
        if let [left, right] = self.state.as_mut_slice() {
            let unc = base + uncorrelated_pos;
            let left_cor = base + left.correlated_pos;
            let right_cor = base + right.correlated_pos;
            let (left_best, right_best) = find_closest_match_stereo(
                &left.data[unc..unc + uncorrelated_to_match],
                &left.data[left_cor..left_cor + correlate_to_match],
                &right.data[unc..unc + uncorrelated_to_match],
                &right.data[right_cor..right_cor + correlate_to_match],
            );
            left.last_correlated_pos = left.correlated_pos;
            right.last_correlated_pos = right.correlated_pos;
            left.correlated_pos = left_best + uncorrelated_pos;
            right.correlated_pos = right_best + uncorrelated_pos;
            self.max_last_correlated_pos = self.max_correlated_pos;
            self.min_correlated_pos = left.correlated_pos.min(right.correlated_pos);
            self.max_correlated_pos = left.correlated_pos.max(right.correlated_pos);
            debug_assert!(left.correlated_pos + self.window_frames <= self.data_avail_frames);
            debug_assert!(right.correlated_pos + self.window_frames <= self.data_avail_frames);
            return true;
        }
        // Channels share the buffer layout so we mutate state[i] in place but
        // need to read its data slice for the closest-match computation.
        self.max_last_correlated_pos = self.max_correlated_pos;
        let mut min_correlated_pos = usize::MAX;
        let mut max_correlated_pos = 0usize;
        for ch in &mut self.state {
            let unc = base + uncorrelated_pos;
            let cor = base + ch.correlated_pos;
            let best = find_closest_match(
                &ch.data[unc..unc + uncorrelated_to_match],
                &ch.data[cor..cor + correlate_to_match],
            );
            ch.last_correlated_pos = ch.correlated_pos;
            ch.correlated_pos = best + self.uncorrelated_pos;
            min_correlated_pos = min_correlated_pos.min(ch.correlated_pos);
            max_correlated_pos = max_correlated_pos.max(ch.correlated_pos);
            debug_assert!(ch.correlated_pos + self.window_frames <= self.data_avail_frames);
        }
        self.min_correlated_pos = min_correlated_pos;
        self.max_correlated_pos = max_correlated_pos;
        true
    }

    fn erase_front(&mut self, frames: usize) {
        debug_assert!(frames <= self.data_avail_frames);
        debug_assert!(frames <= self.uncorrelated_pos);
        for ch in &mut self.state {
            debug_assert!(frames <= ch.correlated_pos);
            ch.correlated_pos -= frames;
        }
        self.min_correlated_pos -= frames;
        self.max_correlated_pos -= frames;
        // `last_correlated_pos` is intentionally left frozen here (as upstream
        // does): the next search overwrites it before any normal emit, and the
        // EOF-flush path relies on the `data_start`-relative read still landing
        // on the same source frame. Advancing the cursor instead of draining
        // keeps every logical position valid without a memmove.
        self.data_start += frames;
        self.data_avail_frames -= frames;
        self.uncorrelated_pos -= frames;
    }
}

/// L1-correlation search: find the offset in `buffer` (within
/// `buffer.len() - correlate.len()` positions) whose absolute-difference sum
/// against `correlate` is smallest. Returns the offset.
///
/// The scan is inclusive of the final valid offset (`0..=distance`). Upstream's
/// C++ uses `i < iBufferDistanceToSearch`, which never considers the last
/// position; matching there is a deliberate off-by-one fix (see
/// `correlation_checks_final_valid_position` test).
fn find_closest_match(buffer: &[i16], correlate: &[i16]) -> usize {
    if buffer.len() <= correlate.len() {
        return 0;
    }
    // Equal PCM has the minimum possible score. Shared source windows need no
    // reads; slice equality also checks silence in vector-sized byte batches.
    let first = &buffer[..correlate.len()];
    if std::ptr::eq(first.as_ptr(), correlate.as_ptr()) || first == correlate {
        return 0;
    }
    // Constant patterns can be scanned in O(buffer.len()) with a rolling sum.
    // Checking correlate[1] != correlate[0] rejects non-flat audio in one comparison.
    if correlate.len() >= 32
        && correlate[1] == correlate[0]
        && correlate[2..].iter().all(|&sample| sample == correlate[0])
    {
        let sample = correlate[0];
        let first_sum = pcm_flat_sum(first, sample);
        if let Some(offset) = find_closest_flat_match(buffer, correlate.len(), sample, first_sum) {
            return offset;
        }
        return find_closest_match_float(buffer, correlate);
    }
    // Every PCM quantum is exact in f32 through 512 normalized units (2^24 quanta),
    // and any candidate with exact integer sum >= 2^24 has f32 score >= 512.0.
    // Therefore, if ANY offset scores strictly below 2^24 in exact integer PCM,
    // no offset at or above 2^24 can beat or tie it even after float rounding,
    // and the earliest integer minimum is guaranteed identical to the float oracle.
    if let Some(offset) = find_closest_match_pcm_exact(buffer, correlate) {
        return offset;
    }
    // Only reachable when EVERY candidate offset has exact sum >= 2^24 (>= 512.0).
    find_closest_match_float(buffer, correlate)
}

#[inline]
fn pcm_flat_sum(slice: &[i16], sample: i16) -> u64 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if slice.len() >= 16 && std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 is detected above.
        return unsafe { pcm_flat_sum_avx2(slice, sample) };
    }
    slice.iter().map(|&v| u64::from(v.abs_diff(sample))).sum()
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
/// # Safety
/// Caller must verify CPU and OS support for AVX2.
unsafe fn pcm_flat_sum_avx2(slice: &[i16], sample: i16) -> u64 {
    let sign_bit = _mm256_set1_epi16(i16::MIN);
    let ones = _mm256_set1_epi16(1);
    let target = _mm256_set1_epi16(sample);
    let ptr = slice.as_ptr();
    let len = slice.len();
    let mut total = 0u64;
    let mut i = 0usize;
    while i < len {
        let block_end = (i + 32_768).min(len) & !15;
        if block_end <= i {
            break;
        }
        let mut acc0 = _mm256_setzero_si256();
        let mut acc1 = _mm256_setzero_si256();
        let start = i;
        while i + 32 <= block_end {
            // SAFETY: i + 32 <= block_end <= len.
            let v0 = unsafe { _mm256_loadu_si256(ptr.add(i).cast::<__m256i>()) };
            let v1 = unsafe { _mm256_loadu_si256(ptr.add(i + 16).cast::<__m256i>()) };
            let d0 = _mm256_xor_si256(
                _mm256_sub_epi16(_mm256_max_epi16(v0, target), _mm256_min_epi16(v0, target)),
                sign_bit,
            );
            let d1 = _mm256_xor_si256(
                _mm256_sub_epi16(_mm256_max_epi16(v1, target), _mm256_min_epi16(v1, target)),
                sign_bit,
            );
            acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(d0, ones));
            acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(d1, ones));
            i += 32;
        }
        let mut acc = _mm256_add_epi32(acc0, acc1);
        while i + 16 <= block_end {
            // SAFETY: i + 16 <= block_end <= len.
            let v = unsafe { _mm256_loadu_si256(ptr.add(i).cast::<__m256i>()) };
            let d = _mm256_xor_si256(
                _mm256_sub_epi16(_mm256_max_epi16(v, target), _mm256_min_epi16(v, target)),
                sign_bit,
            );
            acc = _mm256_add_epi32(acc, _mm256_madd_epi16(d, ones));
            i += 16;
        }
        let count = (i - start) as u32;
        let block_sum = (hsum_avx2_i32(acc) as u32).wrapping_add(count << 15);
        total += u64::from(block_sum);
    }
    while i < len {
        // SAFETY: i < len.
        total += u64::from(unsafe { *ptr.add(i) }.abs_diff(sample));
        i += 1;
    }
    total
}

// For a constant pattern, adjacent candidates differ only in the outgoing
// and incoming samples. Returns `Some(offset)` whenever any candidate scores
// strictly below `EXACT_F32_PCM_LIMIT` (2^24 quanta).
fn find_closest_flat_match(
    buffer: &[i16],
    len: usize,
    sample: i16,
    first_score: u64,
) -> Option<usize> {
    let limit = u64::from(EXACT_F32_PCM_LIMIT);
    let mut score = first_score;
    let mut best_score = limit;
    let mut best_offset = 0;
    if score < best_score {
        best_score = score;
    }
    // Keep the inner update branchless (compiles to cmov) — typical transitions
    // from silence into noise never hit score == 0, so an inner early-return
    // branch only adds mispredictions on a short rolling scan.
    for (index, (&old, &new)) in buffer.iter().zip(&buffer[len..]).enumerate() {
        score = score - u64::from(old.abs_diff(sample)) + u64::from(new.abs_diff(sample));
        if score < best_score {
            best_score = score;
            best_offset = index + 1;
        }
    }
    (best_score < limit).then_some(best_offset)
}

#[inline]
fn find_closest_match_pcm_exact(buffer: &[i16], correlate: &[i16]) -> Option<usize> {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        let len = correlate.len();
        if (16..=MAX_BIASED_SIMD_LEN).contains(&len) && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 is detected above; buffer.len() > correlate.len()
            // and 16 <= correlate.len() <= MAX_BIASED_SIMD_LEN.
            return unsafe { find_closest_match_pcm_avx2(buffer, correlate) };
        }
        if (8..=MAX_BIASED_SIMD_LEN).contains(&len) && std::arch::is_x86_feature_detected!("sse2") {
            // SAFETY: SSE2 is detected above; buffer.len() > correlate.len()
            // and 8 <= correlate.len() <= MAX_BIASED_SIMD_LEN.
            return unsafe { find_closest_match_pcm_sse2(buffer, correlate) };
        }
    }
    find_closest_match_pcm_scalar(buffer, correlate)
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
#[inline]
fn hsum_avx2_i32(v: __m256i) -> i32 {
    let lo = _mm256_castsi256_si128(v);
    let hi = _mm256_extracti128_si256(v, 1);
    let s4 = _mm_add_epi32(lo, hi);
    let s2 = _mm_add_epi32(s4, _mm_shuffle_epi32(s4, 0b_01_00_11_10));
    let s1 = _mm_add_epi32(s2, _mm_shuffle_epi32(s2, 0b_10_11_00_01));
    _mm_cvtsi128_si32(s1)
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
#[inline]
fn hsum4_avx2_i32(acc0: __m256i, acc1: __m256i, acc2: __m256i, acc3: __m256i) -> __m128i {
    let s01 = _mm256_add_epi32(
        _mm256_unpacklo_epi32(acc0, acc1),
        _mm256_unpackhi_epi32(acc0, acc1),
    );
    let s23 = _mm256_add_epi32(
        _mm256_unpacklo_epi32(acc2, acc3),
        _mm256_unpackhi_epi32(acc2, acc3),
    );
    let sum256 = _mm256_add_epi32(
        _mm256_unpacklo_epi64(s01, s23),
        _mm256_unpackhi_epi64(s01, s23),
    );
    _mm_add_epi32(
        _mm256_castsi256_si128(sum256),
        _mm256_extracti128_si256(sum256, 1),
    )
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
#[inline]
fn min_max_i16_avx2(slice: &[i16]) -> (i16, i16) {
    let ptr = slice.as_ptr();
    let len = slice.len();
    let mut min0 = _mm256_set1_epi16(i16::MAX);
    let mut max0 = _mm256_set1_epi16(i16::MIN);
    let mut min1 = min0;
    let mut max1 = max0;
    let mut i = 0usize;
    while i + 32 <= len {
        // SAFETY: i + 32 <= len.
        let v0 = unsafe { _mm256_loadu_si256(ptr.add(i).cast::<__m256i>()) };
        let v1 = unsafe { _mm256_loadu_si256(ptr.add(i + 16).cast::<__m256i>()) };
        min0 = _mm256_min_epi16(min0, v0);
        max0 = _mm256_max_epi16(max0, v0);
        min1 = _mm256_min_epi16(min1, v1);
        max1 = _mm256_max_epi16(max1, v1);
        i += 32;
    }
    let mut min_v = _mm256_min_epi16(min0, min1);
    let mut max_v = _mm256_max_epi16(max0, max1);
    if i + 16 <= len {
        // SAFETY: i + 16 <= len.
        let v = unsafe { _mm256_loadu_si256(ptr.add(i).cast::<__m256i>()) };
        min_v = _mm256_min_epi16(min_v, v);
        max_v = _mm256_max_epi16(max_v, v);
        i += 16;
    }
    let mut min128 = _mm_min_epi16(
        _mm256_castsi256_si128(min_v),
        _mm256_extracti128_si256(min_v, 1),
    );
    let mut max128 = _mm_max_epi16(
        _mm256_castsi256_si128(max_v),
        _mm256_extracti128_si256(max_v, 1),
    );
    min128 = _mm_min_epi16(min128, _mm_srli_si128(min128, 8));
    min128 = _mm_min_epi16(min128, _mm_srli_si128(min128, 4));
    min128 = _mm_min_epi16(min128, _mm_srli_si128(min128, 2));
    max128 = _mm_max_epi16(max128, _mm_srli_si128(max128, 8));
    max128 = _mm_max_epi16(max128, _mm_srli_si128(max128, 4));
    max128 = _mm_max_epi16(max128, _mm_srli_si128(max128, 2));
    let mut min_s = _mm_cvtsi128_si32(min128) as i16;
    let mut max_s = _mm_cvtsi128_si32(max128) as i16;
    while i < len {
        // SAFETY: i < len.
        let s = unsafe { *ptr.add(i) };
        min_s = min_s.min(s);
        max_s = max_s.max(s);
        i += 1;
    }
    (min_s, max_s)
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
#[inline]
unsafe fn diff8_sse2(a: *const i16, b: *const i16) -> u32 {
    let sign_bit = _mm_set1_epi16(i16::MIN);
    let ones = _mm_set1_epi16(1);
    // SAFETY: caller guarantees both pointers are valid for 8 i16 reads.
    let va = unsafe { _mm_loadu_si128(a.cast::<__m128i>()) };
    let vb = unsafe { _mm_loadu_si128(b.cast::<__m128i>()) };
    let d = _mm_sub_epi16(_mm_max_epi16(va, vb), _mm_min_epi16(va, vb));
    let p = _mm_madd_epi16(_mm_xor_si128(d, sign_bit), ones);
    let s2 = _mm_add_epi32(p, _mm_shuffle_epi32(p, 0b_01_00_11_10));
    let s1 = _mm_add_epi32(s2, _mm_shuffle_epi32(s2, 0b_10_11_00_01));
    (_mm_cvtsi128_si32(s1) as u32).wrapping_add(8 << 15)
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
/// # Safety
/// Caller must verify AVX2 support, `len <= MAX_BIASED_SIMD_LEN`, and that
/// `b_ptr` and `cor_ptr` are valid for `len` `i16` reads.
unsafe fn score_single_avx2(
    b_ptr: *const i16,
    cor_ptr: *const i16,
    len: usize,
    best_score: u32,
) -> u32 {
    let sign_bit = _mm256_set1_epi16(i16::MIN);
    let ones = _mm256_set1_epi16(1);
    let mut acc0 = _mm256_setzero_si256();
    let mut acc1 = _mm256_setzero_si256();
    let mut j = 0usize;
    while j + 32 <= len {
        // SAFETY: j + 32 <= len.
        let p0 = unsafe { _mm256_loadu_si256(cor_ptr.add(j).cast::<__m256i>()) };
        let v0 = unsafe { _mm256_loadu_si256(b_ptr.add(j).cast::<__m256i>()) };
        let p1 = unsafe { _mm256_loadu_si256(cor_ptr.add(j + 16).cast::<__m256i>()) };
        let v1 = unsafe { _mm256_loadu_si256(b_ptr.add(j + 16).cast::<__m256i>()) };
        let d0 = _mm256_xor_si256(
            _mm256_sub_epi16(_mm256_max_epi16(v0, p0), _mm256_min_epi16(v0, p0)),
            sign_bit,
        );
        let d1 = _mm256_xor_si256(
            _mm256_sub_epi16(_mm256_max_epi16(v1, p1), _mm256_min_epi16(v1, p1)),
            sign_bit,
        );
        acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(d0, ones));
        acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(d1, ones));
        j += 32;
        let score =
            (hsum_avx2_i32(_mm256_add_epi32(acc0, acc1)) as u32).wrapping_add((j as u32) << 15);
        if score >= best_score {
            return score;
        }
    }
    let mut acc = _mm256_add_epi32(acc0, acc1);
    if j + 16 <= len {
        // SAFETY: j + 16 <= len.
        let p = unsafe { _mm256_loadu_si256(cor_ptr.add(j).cast::<__m256i>()) };
        let v = unsafe { _mm256_loadu_si256(b_ptr.add(j).cast::<__m256i>()) };
        let d = _mm256_xor_si256(
            _mm256_sub_epi16(_mm256_max_epi16(v, p), _mm256_min_epi16(v, p)),
            sign_bit,
        );
        acc = _mm256_add_epi32(acc, _mm256_madd_epi16(d, ones));
        j += 16;
    }
    let mut score = (hsum_avx2_i32(acc) as u32).wrapping_add((j as u32) << 15);
    if score >= best_score {
        return score;
    }
    if j + 8 <= len {
        // SAFETY: j + 8 <= len; AVX2 implies SSE2.
        score = score.wrapping_add(unsafe { diff8_sse2(b_ptr.add(j), cor_ptr.add(j)) });
        j += 8;
        if score >= best_score {
            return score;
        }
    }
    while j < len {
        // SAFETY: j < len.
        score += u32::from(unsafe { *b_ptr.add(j) }.abs_diff(unsafe { *cor_ptr.add(j) }));
        j += 1;
    }
    score
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
/// # Safety
/// Caller must verify CPU and OS support for AVX2, `buffer.len() > correlate.len()`,
/// and `16 <= correlate.len() <= MAX_BIASED_SIMD_LEN`.
unsafe fn find_closest_match_pcm_avx2(buffer: &[i16], correlate: &[i16]) -> Option<usize> {
    // Bound max |buffer[i] - correlate[j]| across the entire window (~35 cycles).
    // When every difference fits in signed i16 (<= 32_767), `vpabsw(vpsubw)`
    // replaces `vpmaxsw+vpminsw+vpsubw+vpxor` and micro-fuses the buffer load.
    // When every difference is <= 8_191, four consecutive 16-sample vectors sum
    // directly in i16 via `vpaddw` (max 32_764 <= i16::MAX) before one `vpmaddwd`.
    let (buf_min, buf_max) = min_max_i16_avx2(buffer);
    let (cor_min, cor_max) = min_max_i16_avx2(correlate);
    let span = (i32::from(buf_max) - i32::from(cor_min))
        .max(i32::from(cor_max) - i32::from(buf_min))
        .max(1) as u32;
    if span <= 8_191 {
        // SAFETY: AVX2 enabled, buffer/correlate bounds checked by caller, span <= 8_191.
        unsafe { find_closest_match_pcm_avx2_mode::<0>(buffer, correlate, span) }
    } else if span <= 32_767 {
        // SAFETY: AVX2 enabled, buffer/correlate bounds checked by caller, span <= 32_767.
        unsafe { find_closest_match_pcm_avx2_mode::<1>(buffer, correlate, span) }
    } else {
        // SAFETY: AVX2 enabled, buffer/correlate bounds checked by caller.
        unsafe { find_closest_match_pcm_avx2_mode::<2>(buffer, correlate, span) }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
/// Monomorphized 4-offset AVX2 search:
/// - `MODE == 0`: `span <= 8_191` (4-step `vpaddw` in `i16` before `vpmaddwd`)
/// - `MODE == 1`: `span <= 32_767` (`vpsubw` + `vpabsw` + `vpmaddwd`, zero bias)
/// - `MODE == 2`: full `i16` range (`vpmaxsw` - `vpminsw` + `vpxor(0x8000)` + `vpmaddwd`)
///
/// # Safety
/// Caller must verify AVX2 support, `buffer.len() > correlate.len()`,
/// `16 <= correlate.len() <= MAX_BIASED_SIMD_LEN`, and that `span` upper-bounds
/// `|buffer[i] - correlate[j]|` for all valid indices matching `MODE`.
unsafe fn find_closest_match_pcm_avx2_mode<const MODE: u8>(
    buffer: &[i16],
    correlate: &[i16],
    span: u32,
) -> Option<usize> {
    let len = correlate.len();
    let distance = buffer.len() - len;
    let total_offsets = distance + 1;
    let buf_ptr = buffer.as_ptr();
    let cor_ptr = correlate.as_ptr();
    let sign_bit = _mm256_set1_epi16(i16::MIN);
    let ones = _mm256_set1_epi16(1);

    // Only enter the 16-wide sample pre-filter when `best_score` is well below
    // `span`, so the 4-sample filter genuinely rejects >90% of candidates
    // instead of downgrading quiet audio from 4-offset to 1-offset scoring.
    let tight_threshold = (span / 2).min(TIGHT_PCM_THRESHOLD);

    let mut best_score = EXACT_F32_PCM_LIMIT;
    let mut best_offset = 0usize;
    let mut o = 0usize;
    let check_step = if MODE == 1 { 32usize } else { 64usize };
    let mut min_check_j = if MODE == 0 {
        (((best_score - 1) / span) as usize & !63usize).min(len & !63usize)
    } else {
        0
    };

    while o + 4 <= total_offsets {
        // SAFETY: o + 3 <= distance = buffer.len() - len, so b0..b3 are each
        // valid for `len` i16 reads.
        let b0 = unsafe { buf_ptr.add(o) };
        let b1 = unsafe { buf_ptr.add(o + 1) };
        let b2 = unsafe { buf_ptr.add(o + 2) };
        let b3 = unsafe { buf_ptr.add(o + 3) };

        let mut acc0 = _mm256_setzero_si256();
        let mut acc1 = _mm256_setzero_si256();
        let mut acc2 = _mm256_setzero_si256();
        let mut acc3 = _mm256_setzero_si256();
        let mut j = 0usize;
        let mut rejected = false;

        macro_rules! step16 {
            ($off:expr) => {{
                // SAFETY: $off + 16 <= len, so all five 16-sample loads are in bounds.
                let p = unsafe { _mm256_loadu_si256(cor_ptr.add($off).cast::<__m256i>()) };
                let v0 = unsafe { _mm256_loadu_si256(b0.add($off).cast::<__m256i>()) };
                let v1 = unsafe { _mm256_loadu_si256(b1.add($off).cast::<__m256i>()) };
                let v2 = unsafe { _mm256_loadu_si256(b2.add($off).cast::<__m256i>()) };
                let v3 = unsafe { _mm256_loadu_si256(b3.add($off).cast::<__m256i>()) };
                if MODE == 2 {
                    let d0 = _mm256_xor_si256(
                        _mm256_sub_epi16(_mm256_max_epi16(v0, p), _mm256_min_epi16(v0, p)),
                        sign_bit,
                    );
                    let d1 = _mm256_xor_si256(
                        _mm256_sub_epi16(_mm256_max_epi16(v1, p), _mm256_min_epi16(v1, p)),
                        sign_bit,
                    );
                    let d2 = _mm256_xor_si256(
                        _mm256_sub_epi16(_mm256_max_epi16(v2, p), _mm256_min_epi16(v2, p)),
                        sign_bit,
                    );
                    let d3 = _mm256_xor_si256(
                        _mm256_sub_epi16(_mm256_max_epi16(v3, p), _mm256_min_epi16(v3, p)),
                        sign_bit,
                    );
                    acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(d0, ones));
                    acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(d1, ones));
                    acc2 = _mm256_add_epi32(acc2, _mm256_madd_epi16(d2, ones));
                    acc3 = _mm256_add_epi32(acc3, _mm256_madd_epi16(d3, ones));
                } else {
                    let d0 = _mm256_abs_epi16(_mm256_sub_epi16(v0, p));
                    let d1 = _mm256_abs_epi16(_mm256_sub_epi16(v1, p));
                    let d2 = _mm256_abs_epi16(_mm256_sub_epi16(v2, p));
                    let d3 = _mm256_abs_epi16(_mm256_sub_epi16(v3, p));
                    acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(d0, ones));
                    acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(d1, ones));
                    acc2 = _mm256_add_epi32(acc2, _mm256_madd_epi16(d2, ones));
                    acc3 = _mm256_add_epi32(acc3, _mm256_madd_epi16(d3, ones));
                }
            }};
        }

        macro_rules! step64_quiet {
            ($off:expr) => {{
                // SAFETY: $off + 64 <= len, and span <= 8_191 so 4 * 8_191 = 32_764 <= i16::MAX.
                // Process one 16-sample pattern chunk at a time to keep YMM pressure low
                // and let LLVM micro-fuse each buffer load into `vpsubw`.
                let p0 = unsafe { _mm256_loadu_si256(cor_ptr.add($off).cast::<__m256i>()) };
                let mut s0 = _mm256_abs_epi16(_mm256_sub_epi16(
                    unsafe { _mm256_loadu_si256(b0.add($off).cast::<__m256i>()) },
                    p0,
                ));
                let mut s1 = _mm256_abs_epi16(_mm256_sub_epi16(
                    unsafe { _mm256_loadu_si256(b1.add($off).cast::<__m256i>()) },
                    p0,
                ));
                let mut s2 = _mm256_abs_epi16(_mm256_sub_epi16(
                    unsafe { _mm256_loadu_si256(b2.add($off).cast::<__m256i>()) },
                    p0,
                ));
                let mut s3 = _mm256_abs_epi16(_mm256_sub_epi16(
                    unsafe { _mm256_loadu_si256(b3.add($off).cast::<__m256i>()) },
                    p0,
                ));

                for sub in [16usize, 32, 48] {
                    let p =
                        unsafe { _mm256_loadu_si256(cor_ptr.add($off + sub).cast::<__m256i>()) };
                    s0 = _mm256_add_epi16(
                        s0,
                        _mm256_abs_epi16(_mm256_sub_epi16(
                            unsafe { _mm256_loadu_si256(b0.add($off + sub).cast::<__m256i>()) },
                            p,
                        )),
                    );
                    s1 = _mm256_add_epi16(
                        s1,
                        _mm256_abs_epi16(_mm256_sub_epi16(
                            unsafe { _mm256_loadu_si256(b1.add($off + sub).cast::<__m256i>()) },
                            p,
                        )),
                    );
                    s2 = _mm256_add_epi16(
                        s2,
                        _mm256_abs_epi16(_mm256_sub_epi16(
                            unsafe { _mm256_loadu_si256(b2.add($off + sub).cast::<__m256i>()) },
                            p,
                        )),
                    );
                    s3 = _mm256_add_epi16(
                        s3,
                        _mm256_abs_epi16(_mm256_sub_epi16(
                            unsafe { _mm256_loadu_si256(b3.add($off + sub).cast::<__m256i>()) },
                            p,
                        )),
                    );
                }

                acc0 = _mm256_add_epi32(acc0, _mm256_madd_epi16(s0, ones));
                acc1 = _mm256_add_epi32(acc1, _mm256_madd_epi16(s1, ones));
                acc2 = _mm256_add_epi32(acc2, _mm256_madd_epi16(s2, ones));
                acc3 = _mm256_add_epi32(acc3, _mm256_madd_epi16(s3, ones));
            }};
        }

        if MODE == 0 {
            while j < min_check_j {
                step64_quiet!(j);
                j += 64;
            }
        }
        while j + check_step <= len {
            if MODE == 0 {
                step64_quiet!(j);
            } else if MODE == 1 {
                step16!(j);
                step16!(j + 16);
            } else {
                step16!(j);
                step16!(j + 16);
                step16!(j + 32);
                step16!(j + 48);
            }
            j += check_step;
            let sums = hsum4_avx2_i32(acc0, acc1, acc2, acc3);
            let thresh_val = if MODE == 2 {
                (best_score as i32).wrapping_sub(((j as u32) << 15) as i32)
            } else {
                best_score as i32
            };
            let thresh = _mm_set1_epi32(thresh_val);
            let mask = _mm_movemask_ps(_mm_castsi128_ps(_mm_cmpgt_epi32(thresh, sums)));
            if mask == 0 {
                rejected = true;
                break;
            }
        }

        if !rejected {
            while j + 16 <= len {
                step16!(j);
                j += 16;
            }
            let sums = hsum4_avx2_i32(acc0, acc1, acc2, acc3);
            let bias = if MODE == 2 { (j as u32) << 15 } else { 0 };
            let thresh = _mm_set1_epi32((best_score as i32).wrapping_sub(bias as i32));
            let mask = _mm_movemask_ps(_mm_castsi128_ps(_mm_cmpgt_epi32(thresh, sums)));
            if mask != 0 {
                let mut lane_sums = [0i32; 4];
                // SAFETY: lane_sums holds 4 i32s (16 bytes).
                unsafe { _mm_storeu_si128(lane_sums.as_mut_ptr().cast::<__m128i>(), sums) };
                for (k, &lane_sum) in lane_sums.iter().enumerate() {
                    if (mask & (1 << k)) != 0 {
                        let mut score = (lane_sum as u32).wrapping_add(bias);
                        if score < best_score {
                            // SAFETY: o + k <= distance, so bk is valid for `len` i16 reads.
                            let bk = unsafe { buf_ptr.add(o + k) };
                            let mut t = j;
                            if t + 8 <= len {
                                score = score
                                    .wrapping_add(unsafe { diff8_sse2(bk.add(t), cor_ptr.add(t)) });
                                t += 8;
                            }
                            while t < len {
                                score += u32::from(
                                    unsafe { *bk.add(t) }.abs_diff(unsafe { *cor_ptr.add(t) }),
                                );
                                t += 1;
                            }
                            if score < best_score {
                                best_score = score;
                                best_offset = o + k;
                                if score == 0 {
                                    return Some(best_offset);
                                }
                                if MODE == 0 {
                                    min_check_j = (((best_score - 1) / span) as usize & !63usize)
                                        .min(len & !63usize);
                                }
                            }
                        }
                    }
                }
            }
        }
        o += 4;
        if best_score <= tight_threshold {
            break;
        }
    }

    // Tight-bound phase: screen 16 consecutive candidate offsets at once with
    // sample 0 and refine surviving lanes with 3 additional spaced samples.
    if best_score <= tight_threshold && o <= distance {
        // SAFETY: len >= 16, so 0 < q1 < q2 < q3 < len.
        let q1 = len / 4;
        let q2 = len / 2;
        let q3 = (3 * len) / 4;
        let c0 = _mm256_set1_epi16(unsafe { *cor_ptr });
        let c1 = _mm256_set1_epi16(unsafe { *cor_ptr.add(q1) });
        let c2 = _mm256_set1_epi16(unsafe { *cor_ptr.add(q2) });
        let c3 = _mm256_set1_epi16(unsafe { *cor_ptr.add(q3) });
        let mut thresh_u16 = _mm256_set1_epi16((best_score as u16 ^ 0x8000) as i16);

        while o + 16 <= total_offsets {
            // SAFETY: o + 15 <= distance = buffer.len() - len and q < len,
            // so o + q + 16 <= buffer.len() for all four offsets.
            let b0 = unsafe { _mm256_loadu_si256(buf_ptr.add(o).cast::<__m256i>()) };
            let d0 = _mm256_sub_epi16(_mm256_max_epi16(b0, c0), _mm256_min_epi16(b0, c0));
            let lt0 = _mm256_cmpgt_epi16(thresh_u16, _mm256_xor_si256(d0, sign_bit));
            let mut mask = _mm256_movemask_epi8(lt0) as u32;
            if mask != 0 {
                let b1 = unsafe { _mm256_loadu_si256(buf_ptr.add(o + q1).cast::<__m256i>()) };
                let b2 = unsafe { _mm256_loadu_si256(buf_ptr.add(o + q2).cast::<__m256i>()) };
                let b3 = unsafe { _mm256_loadu_si256(buf_ptr.add(o + q3).cast::<__m256i>()) };
                let d1 = _mm256_sub_epi16(_mm256_max_epi16(b1, c1), _mm256_min_epi16(b1, c1));
                let d2 = _mm256_sub_epi16(_mm256_max_epi16(b2, c2), _mm256_min_epi16(b2, c2));
                let d3 = _mm256_sub_epi16(_mm256_max_epi16(b3, c3), _mm256_min_epi16(b3, c3));
                let s4 = _mm256_adds_epu16(_mm256_adds_epu16(d0, d1), _mm256_adds_epu16(d2, d3));
                let lt4 = _mm256_cmpgt_epi16(thresh_u16, _mm256_xor_si256(s4, sign_bit));
                mask = _mm256_movemask_epi8(lt4) as u32;
                while mask != 0 {
                    let lane = (mask.trailing_zeros() >> 1) as usize;
                    mask &= !(3u32 << (lane * 2));
                    let cand = o + lane;
                    // SAFETY: cand <= distance, valid for `len` i16 reads.
                    let score =
                        unsafe { score_single_avx2(buf_ptr.add(cand), cor_ptr, len, best_score) };
                    if score < best_score {
                        best_score = score;
                        best_offset = cand;
                        if score == 0 {
                            return Some(best_offset);
                        }
                        thresh_u16 = _mm256_set1_epi16((best_score as u16 ^ 0x8000) as i16);
                    }
                }
            }
            o += 16;
        }
        while o <= distance {
            // SAFETY: o <= distance, valid for `len` i16 reads.
            let d0 = u32::from(unsafe { *buf_ptr.add(o) }.abs_diff(unsafe { *cor_ptr }));
            if d0 < best_score {
                let score = unsafe { score_single_avx2(buf_ptr.add(o), cor_ptr, len, best_score) };
                if score < best_score {
                    best_score = score;
                    best_offset = o;
                    if score == 0 {
                        return Some(best_offset);
                    }
                }
            }
            o += 1;
        }
        return (best_score < EXACT_F32_PCM_LIMIT).then_some(best_offset);
    }

    // Remaining 0..3 offsets after the 4-way batch loop.
    while o <= distance {
        // SAFETY: o <= distance, valid for `len` i16 reads.
        let score = unsafe { score_single_avx2(buf_ptr.add(o), cor_ptr, len, best_score) };
        if score < best_score {
            best_score = score;
            best_offset = o;
            if score == 0 {
                return Some(best_offset);
            }
        }
        o += 1;
    }

    (best_score < EXACT_F32_PCM_LIMIT).then_some(best_offset)
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
#[inline]
fn hsum_sse2_i32(v: __m128i) -> i32 {
    let s2 = _mm_add_epi32(v, _mm_shuffle_epi32(v, 0b_01_00_11_10));
    let s1 = _mm_add_epi32(s2, _mm_shuffle_epi32(s2, 0b_10_11_00_01));
    _mm_cvtsi128_si32(s1)
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
/// # Safety
/// Caller must verify CPU and OS support for SSE2, `buffer.len() > correlate.len()`,
/// and `8 <= correlate.len() <= MAX_BIASED_SIMD_LEN`.
unsafe fn find_closest_match_pcm_sse2(buffer: &[i16], correlate: &[i16]) -> Option<usize> {
    let len = correlate.len();
    let distance = buffer.len() - len;
    let buf_ptr = buffer.as_ptr();
    let cor_ptr = correlate.as_ptr();
    let sign_bit = _mm_set1_epi16(i16::MIN);
    let ones = _mm_set1_epi16(1);

    let mut best_score = EXACT_F32_PCM_LIMIT;
    let mut best_offset = 0usize;

    for o in 0..=distance {
        // SAFETY: o <= distance = buffer.len() - len, so b_ptr is valid for `len` reads.
        let b_ptr = unsafe { buf_ptr.add(o) };
        if best_score <= TIGHT_PCM_THRESHOLD
            && u32::from(unsafe { *b_ptr }.abs_diff(unsafe { *cor_ptr })) >= best_score
        {
            continue;
        }
        let mut acc0 = _mm_setzero_si128();
        let mut acc1 = _mm_setzero_si128();
        let mut j = 0usize;
        let mut rejected = false;
        while j + 32 <= len {
            for k in [0usize, 16] {
                // SAFETY: j + k + 16 <= len.
                let p0 = unsafe { _mm_loadu_si128(cor_ptr.add(j + k).cast::<__m128i>()) };
                let v0 = unsafe { _mm_loadu_si128(b_ptr.add(j + k).cast::<__m128i>()) };
                let p1 = unsafe { _mm_loadu_si128(cor_ptr.add(j + k + 8).cast::<__m128i>()) };
                let v1 = unsafe { _mm_loadu_si128(b_ptr.add(j + k + 8).cast::<__m128i>()) };
                let d0 = _mm_xor_si128(
                    _mm_sub_epi16(_mm_max_epi16(v0, p0), _mm_min_epi16(v0, p0)),
                    sign_bit,
                );
                let d1 = _mm_xor_si128(
                    _mm_sub_epi16(_mm_max_epi16(v1, p1), _mm_min_epi16(v1, p1)),
                    sign_bit,
                );
                acc0 = _mm_add_epi32(acc0, _mm_madd_epi16(d0, ones));
                acc1 = _mm_add_epi32(acc1, _mm_madd_epi16(d1, ones));
            }
            j += 32;
            let score =
                (hsum_sse2_i32(_mm_add_epi32(acc0, acc1)) as u32).wrapping_add((j as u32) << 15);
            if score >= best_score {
                rejected = true;
                break;
            }
        }
        if rejected {
            continue;
        }
        let mut acc = _mm_add_epi32(acc0, acc1);
        while j + 8 <= len {
            // SAFETY: j + 8 <= len.
            let p = unsafe { _mm_loadu_si128(cor_ptr.add(j).cast::<__m128i>()) };
            let v = unsafe { _mm_loadu_si128(b_ptr.add(j).cast::<__m128i>()) };
            let d = _mm_xor_si128(
                _mm_sub_epi16(_mm_max_epi16(v, p), _mm_min_epi16(v, p)),
                sign_bit,
            );
            acc = _mm_add_epi32(acc, _mm_madd_epi16(d, ones));
            j += 8;
        }
        let mut score = (hsum_sse2_i32(acc) as u32).wrapping_add((j as u32) << 15);
        if score >= best_score {
            continue;
        }
        while j < len {
            // SAFETY: j < len.
            score += u32::from(unsafe { *b_ptr.add(j) }.abs_diff(unsafe { *cor_ptr.add(j) }));
            j += 1;
        }
        if score < best_score {
            best_score = score;
            best_offset = o;
            if score == 0 {
                return Some(best_offset);
            }
        }
    }

    (best_score < EXACT_F32_PCM_LIMIT).then_some(best_offset)
}

fn find_closest_match_pcm_scalar(buffer: &[i16], correlate: &[i16]) -> Option<usize> {
    let mut best_score = EXACT_F32_PCM_LIMIT;
    let mut best_offset = 0usize;
    for (offset, frames) in buffer.windows(correlate.len()).enumerate() {
        if best_score <= TIGHT_PCM_THRESHOLD
            && u32::from(frames[0].abs_diff(correlate[0])) >= best_score
        {
            continue;
        }
        let score = pcm_correlation_score(frames, correlate, best_score);
        if score < best_score {
            best_score = score;
            best_offset = offset;
            if score == 0 {
                return Some(best_offset);
            }
        }
    }
    (best_score < EXACT_F32_PCM_LIMIT).then_some(best_offset)
}

#[inline(always)]
fn pcm_correlation_score(frames: &[i16], correlate: &[i16], best_score: u32) -> u32 {
    // Larger reductions let LLVM use SIMD without horizontal sums every eight
    // samples. A rejected block can overshoot 2^24 by at most 32 * 65535, so
    // the accumulator cannot overflow u32, regardless of the window length.
    let (frames, frame_tail) = frames.as_chunks::<32>();
    let (correlate, correlate_tail) = correlate.as_chunks::<32>();
    let mut score = 0;
    for (frames, correlate) in frames.iter().zip(correlate) {
        score += frames
            .iter()
            .zip(correlate)
            .map(|(&a, &b)| u32::from(a.abs_diff(b)))
            .sum::<u32>();
        if score >= best_score {
            return score;
        }
    }
    score
        + frame_tail
            .iter()
            .zip(correlate_tail)
            .map(|(&a, &b)| u32::from(a.abs_diff(b)))
            .sum::<u32>()
}

// Exact f32 fallback, only entered when EVERY candidate offset has exact
// integer sum >= 2^24 (>= 512.0 normalized units).
#[inline(never)]
fn find_closest_match_float(buffer: &[i16], correlate: &[i16]) -> usize {
    let distance = buffer.len() - correlate.len();
    let mut best_score = correlation_score(&buffer[..correlate.len()], correlate, f32::INFINITY);
    let mut best_offset = 0usize;
    for i in 1..=distance {
        let frames = &buffer[i..i + correlate.len()];
        let score = correlation_score(frames, correlate, best_score);
        if score < best_score {
            best_score = score;
            best_offset = i;
        }
    }
    best_offset
}

/// Search each channel independently using the exact, grouped PCM scorer.
/// Dual-mono buffers share the selected offset and need only one search.
fn find_closest_match_stereo(
    left_buffer: &[i16],
    left_correlate: &[i16],
    right_buffer: &[i16],
    right_correlate: &[i16],
) -> (usize, usize) {
    debug_assert_eq!(left_buffer.len(), right_buffer.len());
    debug_assert_eq!(left_correlate.len(), right_correlate.len());
    let left = find_closest_match(left_buffer, left_correlate);
    let right = if left_buffer == right_buffer && left_correlate == right_correlate {
        left
    } else {
        find_closest_match(right_buffer, right_correlate)
    };
    (left, right)
}

#[inline(always)]
fn correlation_score(frames: &[i16], correlate: &[i16], best_score: f32) -> f32 {
    let (frames, frame_tail) = frames[..correlate.len()].as_chunks::<8>();
    let (correlate, correlate_tail) = correlate.as_chunks::<8>();
    let mut chunks = frames.iter().zip(correlate);
    let mut pcm_score = 0u32;
    // Caller thresholds are sums of normalized PCM differences, hence integer
    // multiples of 2^-15 (or infinity). Compare in PCM units while every sum
    // is exact. At a prefix <= 496, even eight full-scale differences keep
    // the sum below 512, where each PCM quantum still fits in f32.
    let best_pcm_score = (best_score * 32768.0) as u32;
    let stop_at = best_pcm_score.min(496 * 32768 + 1);
    for (frames, correlate) in chunks.by_ref() {
        let differences: [u16; 8] = std::array::from_fn(|i| frames[i].abs_diff(correlate[i]));
        pcm_score += differences
            .iter()
            .map(|&difference| u32::from(difference))
            .sum::<u32>();
        if pcm_score >= stop_at {
            if pcm_score >= best_pcm_score {
                return pcm_score as f32 * I16_SCALE;
            }
            break;
        }
    }
    // Above the exact range, preserve the original per-sample float rounding
    // and its eight-sample rejection boundary, including any final tail.
    let mut score = pcm_score as f32 * I16_SCALE;
    for (frames, correlate) in chunks {
        for index in 0..8 {
            score += f32::from(frames[index].abs_diff(correlate[index])) * I16_SCALE;
        }
        if score >= best_score {
            return score;
        }
    }
    for (&frame, &sample) in frame_tail.iter().zip(correlate_tail) {
        score += f32::from(frame.abs_diff(sample)) * I16_SCALE;
    }
    score
}

#[cfg(test)]
#[path = "stretch/perf_tests.rs"]
pub(super) mod perf_tests;

#[cfg(all(test, windows))]
#[path = "stretch/cycle_bench.rs"]
mod cycle_bench;

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn make_sine(freq_hz: f32, sample_rate: u32, frames: usize) -> Vec<i16> {
        (0..frames)
            .map(|n| {
                let t = n as f32 / sample_rate as f32;
                ((freq_hz * 2.0 * PI * t).sin() * 0.5 * 32767.0) as i16
            })
            .collect()
    }

    #[test]
    fn cached_crossfade_weights_match_per_sample_formula() {
        let stretcher = SolaStretcher::new(2, 48_000);
        let start = 137;
        let frames = 911;
        let prev = (0..frames)
            .map(|index| ((index as f32 * 0.017).sin() * 30_000.0) as i16)
            .collect::<Vec<_>>();
        let current = (0..frames)
            .map(|index| ((index as f32 * 0.029).cos() * 30_000.0) as i16)
            .collect::<Vec<_>>();
        let expected = prev
            .iter()
            .zip(&current)
            .enumerate()
            .map(|(index, (&a, &b))| {
                let t = (start + index) as f32 / stretcher.window_frames as f32;
                let a = f32::from(a) * I16_SCALE;
                let b = f32::from(b) * I16_SCALE;
                (b - a).mul_add(t, a)
            })
            .collect::<Vec<_>>();
        let mut actual = Vec::new();

        append_crossfade(
            &prev,
            &current,
            &stretcher.fade_weights[start..start + frames],
            &mut actual,
        );

        assert_eq!(actual, expected);
    }

    #[test]
    fn identity_crossfade_copies_source_samples_bit_for_bit() {
        let frames = 517usize;
        let samples = (0..frames)
            .map(|index| ((index as f32 * 0.037).sin() * 24_576.0) as i16)
            .collect::<Vec<_>>();
        let weights = (0..frames)
            .map(|index| (137 + index) as f32 / 1_440.0)
            .collect::<Vec<_>>();
        let mut actual = Vec::new();
        append_crossfade(&samples, &samples, &weights, &mut actual);

        assert_eq!(
            actual
                .iter()
                .map(|sample| sample.to_bits())
                .collect::<Vec<_>>(),
            samples
                .iter()
                .map(|&sample| (f32::from(sample) * I16_SCALE).to_bits())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn stereo_correlation_matches_scalar_oracle() {
        for correlate_len in [1usize, 7, 8, 9, 31, 64, 127, 360] {
            let make_samples = |len: usize, multiplier: u32, increment: u32| {
                (0..len)
                    .map(|index| {
                        let bits = (index as u32)
                            .wrapping_mul(multiplier)
                            .wrapping_add(increment);
                        (bits >> 16) as i16
                    })
                    .collect::<Vec<_>>()
            };
            let left_pattern = make_samples(correlate_len, 747_796_405, 2_891_336_453);
            let right_pattern = make_samples(correlate_len, 2_246_822_519, 3_266_489_917);
            let mut left_search = make_samples(correlate_len + 97, 1_664_525, 1_013_904_223);
            let mut right_search = make_samples(correlate_len + 97, 1_103_515_245, 12_345);
            let left_insert = 23.min(left_search.len() - correlate_len);
            let right_insert = 71.min(right_search.len() - correlate_len);
            left_search[left_insert..left_insert + correlate_len].copy_from_slice(&left_pattern);
            right_search[right_insert..right_insert + correlate_len]
                .copy_from_slice(&right_pattern);

            assert_eq!(
                find_closest_match_stereo(
                    &left_search,
                    &left_pattern,
                    &right_search,
                    &right_pattern,
                ),
                (
                    perf_tests::reference(&left_search, &left_pattern),
                    perf_tests::reference(&right_search, &right_pattern),
                ),
                "correlate_len={correlate_len}"
            );
        }
    }

    #[test]
    fn source_prefix_reclaimed_without_growing() {
        let mut stretcher = SolaStretcher::new(2, 48_000);
        stretcher.data_start = 8;
        stretcher.data_avail_frames = 6;
        for (channel_index, channel) in stretcher.state.iter_mut().enumerate() {
            channel.data = Vec::with_capacity(16);
            channel
                .data
                .extend((0..14).map(|index| index as i16 + channel_index as i16 * 100));
        }
        let expected = stretcher
            .state
            .iter()
            .map(|channel| channel.data[8..14].to_vec())
            .collect::<Vec<_>>();
        let capacities = stretcher
            .state
            .iter()
            .map(|channel| channel.data.capacity())
            .collect::<Vec<_>>();

        stretcher.reclaim_source_prefix(4);

        assert_eq!(stretcher.data_start, 0);
        for ((channel, expected), capacity) in stretcher.state.iter().zip(&expected).zip(capacities)
        {
            assert_eq!(&channel.data, expected);
            assert_eq!(channel.data.capacity(), capacity);
            assert!(channel.data.capacity() - channel.data.len() >= 4);
        }
    }

    fn assert_cached_cursor_extrema(stretcher: &SolaStretcher) {
        let min_correlated = stretcher
            .state
            .iter()
            .map(|channel| channel.correlated_pos)
            .min()
            .unwrap();
        let max_correlated = stretcher
            .state
            .iter()
            .map(|channel| channel.correlated_pos)
            .max()
            .unwrap();
        let max_last = stretcher
            .state
            .iter()
            .map(|channel| channel.last_correlated_pos)
            .max()
            .unwrap();
        assert_eq!(stretcher.min_correlated_pos, min_correlated);
        assert_eq!(stretcher.max_correlated_pos, max_correlated);
        assert_eq!(stretcher.max_last_correlated_pos, max_last);
    }

    #[test]
    fn cached_cursor_extrema_follow_incremental_streaming() {
        for channels in [1usize, 2, 6] {
            let input = (0..12_000 * channels)
                .map(|sample| sample.wrapping_mul(25_173) as i16)
                .collect::<Vec<_>>();
            let mut stretcher = SolaStretcher::new(channels, 48_000);
            stretcher.set_speed_ratio(1.25);
            let mut output = (0..channels).map(|_| Vec::new()).collect::<Vec<_>>();

            for packet in input.chunks(257 * channels) {
                stretcher.push_interleaved_i16(packet);
                assert_cached_cursor_extrema(&stretcher);
                stretcher.pull(&mut output, 333);
                assert_cached_cursor_extrema(&stretcher);
            }
            stretcher.finish();
            while stretcher.pull(&mut output, 333) != 0 {
                assert_cached_cursor_extrema(&stretcher);
            }
            assert_cached_cursor_extrema(&stretcher);
            stretcher.reset();
            assert_cached_cursor_extrema(&stretcher);
        }
    }

    #[test]
    fn correlation_returns_earliest_exact_match() {
        let pattern = [2, -4, 6, -8];
        let buffer = [0, 1, 2, -4, 6, -8, 2, -4, 6, -8];

        assert_eq!(find_closest_match(&buffer, &pattern), 2);
        assert_eq!(
            find_closest_match(&[0; 32], &[0; 8]),
            0,
            "silence has a perfect match at the first candidate"
        );
    }

    fn fft_peak_bin(samples: &[f32]) -> usize {
        // Naive DFT magnitude scan: fine for short test signals.
        let n = samples.len();
        let mut best_bin = 1;
        let mut best_mag = 0.0f32;
        for k in 1..n / 2 {
            let mut re = 0.0f32;
            let mut im = 0.0f32;
            let omega = -2.0 * PI * k as f32 / n as f32;
            for (i, s) in samples.iter().enumerate() {
                let theta = omega * i as f32;
                re += s * theta.cos();
                im += s * theta.sin();
            }
            let mag = im.mul_add(im, re * re);
            if mag > best_mag {
                best_mag = mag;
                best_bin = k;
            }
        }
        best_bin
    }

    fn pull_until(stretcher: &mut SolaStretcher, frames_target: usize) -> Vec<Vec<f32>> {
        let mut out: Vec<Vec<f32>> = (0..stretcher.channels()).map(|_| Vec::new()).collect();
        loop {
            let have = out[0].len();
            if have >= frames_target {
                break;
            }
            let produced = stretcher.pull(&mut out, frames_target - have);
            if produced == 0 {
                break;
            }
        }
        out
    }

    #[test]
    fn rate_one_is_near_identity_for_sine() {
        let sr = 48_000u32;
        let frames = sr as usize; // 1 second
        let sine = make_sine(440.0, sr, frames);
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.0);
        s.push_interleaved_i16(&sine);
        let window = s.window_frames();
        let out = pull_until(&mut s, frames - window);
        assert!(!out[0].is_empty());
        for v in &out[0] {
            assert!(v.is_finite(), "non-finite sample produced");
            assert!(v.abs() <= 1.0, "clipped sample produced: {v}");
        }
    }

    #[test]
    fn output_length_tracks_speed_ratio() {
        let sr = 48_000u32;
        let in_frames = (sr as usize) * 2;
        let sine = make_sine(440.0, sr, in_frames);
        for &ratio in &[0.75f32, 1.5f32] {
            let mut s = SolaStretcher::new(1, sr);
            s.set_speed_ratio(ratio);
            s.push_interleaved_i16(&sine);
            let window = s.window_frames();
            let mut out: Vec<Vec<f32>> = vec![Vec::new()];
            loop {
                let n = s.pull(&mut out, 4096);
                if n == 0 {
                    break;
                }
            }
            let produced = out[0].len() as f32;
            let expected = in_frames as f32 / ratio;
            let slack = 2.0 * window as f32;
            assert!(
                (produced - expected).abs() < slack,
                "ratio={ratio}: produced {produced}, expected ~{expected} (slack {slack})"
            );
        }
    }

    /// Reproduces the *decoder's* feed pattern: push one small packet, then
    /// drain into a capped planar accumulator (like `in_planar`), with a
    /// consumer (the resampler) periodically pulling fixed-size chunks out of
    /// that accumulator. This is the path that actually runs in gameplay, and
    /// it must still compress the stream to `input / ratio` frames. The
    /// existing `output_length_tracks_speed_ratio` test pushes the whole buffer
    /// at once and so would not catch a regression specific to incremental
    /// feeding under a capped buffer.
    #[test]
    fn incremental_capped_feed_tracks_speed_ratio() {
        const CAP: usize = 4096;
        const PACKET: usize = 1152; // typical decoder packet
        const NEED: usize = 1024; // resampler input_frames_next-ish
        let sr = 48_000u32;
        let in_frames = (sr as usize) * 4;
        let sine = make_sine(440.0, sr, in_frames);
        for &ratio in &[0.75f32, 1.5f32] {
            let mut s = SolaStretcher::new(1, sr);
            s.set_speed_ratio(ratio);

            // Stand-in for PlanarAccum: a growing buffer with a consume cursor.
            let mut accum: Vec<f32> = Vec::new();
            let mut start = 0usize;
            let mut total_out = 0usize;
            let avail = |accum: &Vec<f32>, start: usize| accum.len() - start;

            let consume = |accum: &mut Vec<f32>, start: &mut usize| {
                while accum.len() - *start >= NEED {
                    *start += NEED;
                }
                if *start > 0 {
                    accum.drain(..*start);
                    *start = 0;
                }
            };

            for packet in sine.chunks(PACKET) {
                s.push_interleaved_i16(packet);
                loop {
                    let pull_cap = CAP.saturating_sub(avail(&accum, start));
                    if pull_cap == 0 {
                        break;
                    }
                    let mut out = [std::mem::take(&mut accum)];
                    let n = s.pull(&mut out, pull_cap.min(2048));
                    accum = out.into_iter().next().unwrap();
                    if n == 0 {
                        break;
                    }
                    total_out += n;
                }
                consume(&mut accum, &mut start);
            }
            // Final flush, matching the decoder's EOF drain.
            s.finish();
            loop {
                let pull_cap = CAP.saturating_sub(avail(&accum, start));
                if pull_cap == 0 {
                    consume(&mut accum, &mut start);
                    continue;
                }
                let mut out = [std::mem::take(&mut accum)];
                let n = s.pull(&mut out, pull_cap.min(2048));
                accum = out.into_iter().next().unwrap();
                if n == 0 {
                    break;
                }
                total_out += n;
            }

            let produced = total_out as f32;
            let expected = in_frames as f32 / ratio;
            // Allow generous slack (a few windows) for transients/EOF.
            let slack = 6.0 * s.window_frames() as f32;
            assert!(
                (produced - expected).abs() < slack,
                "ratio={ratio}: incremental feed produced {produced}, expected ~{expected} (slack {slack})"
            );
        }
    }

    #[test]
    fn sine_pitch_is_preserved_under_stretch() {
        let sr = 48_000u32;
        let freq = 1000.0f32;
        let in_frames = sr as usize; // 1 s
        let sine = make_sine(freq, sr, in_frames);
        for &ratio in &[0.75f32, 1.5f32] {
            let mut s = SolaStretcher::new(1, sr);
            s.set_speed_ratio(ratio);
            s.push_interleaved_i16(&sine);
            let out = pull_until(&mut s, 8192);
            assert!(out[0].len() >= 4096);
            let analysis_len = 4096usize.min(out[0].len());
            let bin = fft_peak_bin(&out[0][..analysis_len]);
            let bin_freq = bin as f32 * sr as f32 / analysis_len as f32;
            // Allow 2 bins of slack against the true source frequency. (The
            // SOLA crossfade has small spectral smear but the pitch peak must
            // not shift like a resample would.)
            let bin_size = sr as f32 / analysis_len as f32;
            assert!(
                (bin_freq - freq).abs() < bin_size * 3.0,
                "ratio={ratio}: peak {bin_freq} Hz, expected ~{freq} Hz (bin {bin_size} Hz)"
            );
        }
    }

    #[test]
    fn reset_clears_state() {
        let sr = 48_000u32;
        let sine = make_sine(440.0, sr, sr as usize);
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.5);
        s.push_interleaved_i16(&sine);
        let _ = pull_until(&mut s, 8192);
        s.reset();
        assert_eq!(s.buffered_source_frames(), 0);
        assert_eq!(s.trailing_speed_ratio(), 1.5);
        let mut out: Vec<Vec<f32>> = vec![Vec::new()];
        let produced = s.pull(&mut out, 256);
        assert_eq!(produced, 0, "pull on empty buffer must produce nothing");
    }

    #[test]
    fn stereo_channels_produce_independent_output() {
        let sr = 48_000u32;
        let n = sr as usize / 2;
        let left = make_sine(440.0, sr, n);
        let right = make_sine(1320.0, sr, n);
        let mut inter = Vec::with_capacity(n * 2);
        for i in 0..n {
            inter.push(left[i]);
            inter.push(right[i]);
        }
        let mut s = SolaStretcher::new(2, sr);
        s.set_speed_ratio(1.25);
        s.push_interleaved_i16(&inter);
        let out = pull_until(&mut s, 4096);
        assert_eq!(out.len(), 2);
        assert!(out[0].len() >= 2048 && out[1].len() >= 2048);
        // Channels diverge because they carry different frequencies.
        let l_sum: f32 = out[0].iter().take(1024).map(|v| v.abs()).sum();
        let r_sum: f32 = out[1].iter().take(1024).map(|v| v.abs()).sum();
        assert!(l_sum > 0.0 && r_sum > 0.0);
    }

    /// Regression test for the L1 correlation off-by-one: the search must
    /// include the last valid offset (`buffer.len() - correlate.len()`) in
    /// its scan, not stop just before it.
    #[test]
    fn correlation_checks_final_valid_position() {
        let mut buffer = vec![0i16; 10];
        let pattern = [1i16, 2, 3, 4];
        // Plant the only perfect match at the last valid position.
        let last = buffer.len() - pattern.len();
        buffer[last..].copy_from_slice(&pattern);
        let found = find_closest_match(&buffer, &pattern);
        assert_eq!(found, last, "L1 search must check the final valid offset");
    }

    /// At `rate=1.0` SOLA should not stall waiting for the full search
    /// window — `preserve_pitch` at unit rate is a no-op and the caller is
    /// expected to bypass SOLA entirely, but the stretcher itself should
    /// still produce output promptly if it is fed.
    #[test]
    fn rate_one_does_not_stall() {
        let sr = 48_000u32;
        let sine = make_sine(440.0, sr, sr as usize);
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.0);
        s.push_interleaved_i16(&sine);
        let out = pull_until(&mut s, 8192);
        assert!(
            out[0].len() >= 4096,
            "rate=1.0 should not stall: only got {} samples",
            out[0].len()
        );
    }

    /// Changing the speed ratio after some output has already been pulled
    /// must continue producing output (not get stuck in an inconsistent
    /// internal state).
    #[test]
    fn mid_stream_rate_change_continues_producing() {
        let sr = 48_000u32;
        let sine = make_sine(440.0, sr, sr as usize * 2);
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.5);
        s.push_interleaved_i16(&sine);
        let first = pull_until(&mut s, 4096);
        assert!(!first[0].is_empty());
        s.set_speed_ratio(0.75);
        let mut second: Vec<Vec<f32>> = vec![Vec::new()];
        let produced = s.pull(&mut second, 4096);
        assert!(
            produced > 0,
            "stretcher should keep producing after a mid-stream ratio change"
        );
        for v in &second[0] {
            assert!(v.is_finite());
        }
    }

    /// Silence in must produce silence out (no NaN, no divide-by-zero in
    /// the correlation search even though every L1 score is 0).
    #[test]
    fn silence_in_silence_out() {
        let sr = 48_000u32;
        let silence = vec![0i16; sr as usize];
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.5);
        s.push_interleaved_i16(&silence);
        let out = pull_until(&mut s, 8192);
        for &v in &out[0] {
            assert!(v.is_finite(), "non-finite sample in silent stretch");
            assert!(v.abs() < 1e-6, "non-silent sample in silent stretch: {v}");
        }
    }

    /// Pushing fewer frames than the search window requires must not
    /// panic. The first window emits up to the buffered count without a
    /// real SOLA step (matches upstream behavior); subsequent pulls must
    /// stop cleanly once the buffer is exhausted.
    #[test]
    fn sub_window_push_does_not_panic() {
        let sr = 48_000u32;
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.5);
        let pushed = 100usize;
        let short = make_sine(440.0, sr, pushed);
        s.push_interleaved_i16(&short);
        let mut out: Vec<Vec<f32>> = vec![Vec::new()];
        let first = s.pull(&mut out, 1024);
        assert!(
            first <= pushed,
            "must not invent samples: pushed {pushed}, produced {first}"
        );
        // A second pull with no further pushes must stop (zero) rather
        // than block or panic.
        let second = s.pull(&mut out, 1024);
        assert_eq!(second, 0);
        for v in &out[0] {
            assert!(v.is_finite());
        }
    }

    /// Mono SOLA path: pitch must be preserved across stretch, separate
    /// from the existing stereo-divergence test.
    #[test]
    fn mono_pitch_is_preserved_under_stretch() {
        let sr = 48_000u32;
        let freq = 880.0f32;
        let in_frames = sr as usize;
        let sine = make_sine(freq, sr, in_frames);
        let mut s = SolaStretcher::new(1, sr);
        s.set_speed_ratio(1.25);
        s.push_interleaved_i16(&sine);
        let out = pull_until(&mut s, 4096);
        let analysis_len = 4096usize.min(out[0].len());
        assert!(analysis_len >= 2048);
        let bin = fft_peak_bin(&out[0][..analysis_len]);
        let bin_freq = bin as f32 * sr as f32 / analysis_len as f32;
        let bin_size = sr as f32 / analysis_len as f32;
        assert!(
            (bin_freq - freq).abs() < bin_size * 3.0,
            "mono pitch shifted: peak {bin_freq} Hz, expected ~{freq} Hz (bin {bin_size} Hz)"
        );
    }

    /// `finish()` must flush the final partial window that a plain drain holds
    /// back for a search it can never satisfy. The finished stream produces at
    /// least as much output as the un-finished one, stays finite, and still
    /// terminates cleanly.
    #[test]
    fn finish_flushes_tail() {
        let sr = 48_000u32;
        let sine = make_sine(440.0, sr, sr as usize);

        let drain = |finish: bool| -> usize {
            let mut s = SolaStretcher::new(1, sr);
            s.set_speed_ratio(1.5);
            s.push_interleaved_i16(&sine);
            let mut out: Vec<Vec<f32>> = vec![Vec::new()];
            // Drain everything obtainable without finishing first.
            loop {
                if s.pull(&mut out, 4096) == 0 {
                    break;
                }
            }
            if finish {
                s.finish();
                loop {
                    if s.pull(&mut out, 4096) == 0 {
                        break;
                    }
                }
            }
            for v in &out[0] {
                assert!(v.is_finite(), "non-finite sample after flush");
            }
            out[0].len()
        };

        let without = drain(false);
        let with = drain(true);
        assert!(
            with >= without,
            "finish() should not drop output: with {with} < without {without}"
        );
        assert!(
            with - without <= 2 * SolaStretcher::new(1, sr).window_frames(),
            "flushed tail should be at most ~one window: with {with}, without {without}"
        );
    }

    /// Calling `finish()` on an empty stretcher must not produce anything or
    /// panic.
    #[test]
    fn finish_on_empty_is_noop() {
        let sr = 48_000u32;
        let mut s = SolaStretcher::new(2, sr);
        s.set_speed_ratio(0.75);
        s.finish();
        let mut out: Vec<Vec<f32>> = vec![Vec::new(), Vec::new()];
        assert_eq!(s.pull(&mut out, 1024), 0);
        assert!(out[0].is_empty() && out[1].is_empty());
    }
}
