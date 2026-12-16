//! Runtime CPU dispatch, the only module that may use `unsafe`.
//!
//! Hot kernels are written once as portable Rust shaped for vectorization.
//! [`dispatch`] runs a [`Kernel`] either as compiled for the baseline target or
//! inlined into a wrapper compiled with AVX2, where LLVM vectorizes the same
//! operations with 256-bit registers. `Kernel::run` must be `#[inline(always)]`
//! (as must everything hot beneath it): closures proved unreliable, since LLVM
//! declined to inline a large closure body and compiled it for the baseline. Both versions
//! evaluate identical integer and IEEE single-precision operations (AVX2 does
//! not enable FMA contraction), so their output is bit-identical.
//!
//! Building with `--cfg deadlib_image_jpeg_portable` compiles dispatch out, to
//! measure or fuzz the baseline kernels on an AVX2-capable machine.

/// A unit of hot work; `run` must be `#[inline(always)]`.
pub(crate) trait Kernel {
    type Output;
    fn run(self) -> Self::Output;
}

/// Run `kernel`, compiled with AVX2 when the CPU supports it.
#[inline(always)]
pub(crate) fn dispatch<K: Kernel>(kernel: K) -> K::Output {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if !portable_forced() && std::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 support was detected on this CPU just above; `avx2`
        // only inlines the safe kernel into AVX2-enabled code.
        #[allow(unsafe_code)]
        return unsafe { avx2(kernel) };
    }
    kernel.run()
}

#[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
#[target_feature(enable = "avx2")]
fn avx2<K: Kernel>(kernel: K) -> K::Output {
    kernel.run()
}

#[cfg(test)]
thread_local! {
    static PORTABLE: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// Run `f` with dispatch restricted to the baseline target on this thread.
#[cfg(test)]
pub(crate) fn portable<R>(f: impl FnOnce() -> R) -> R {
    PORTABLE.with(|flag| flag.set(true));
    let result = f();
    PORTABLE.with(|flag| flag.set(false));
    result
}

#[cfg(any(test, all(target_arch = "x86_64", not(deadlib_image_jpeg_portable))))]
#[inline(always)]
fn portable_forced() -> bool {
    #[cfg(test)]
    {
        PORTABLE.with(|flag| flag.get())
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// Find the next JPEG marker prefix, or the length if there is none.
pub(crate) fn find_ff(bytes: &[u8]) -> usize {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if bytes.len() >= 32 && !portable_forced() && std::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 is available and the kernel loads complete chunks only.
        #[allow(unsafe_code)]
        return unsafe { x86::find_ff(bytes) };
    }
    find_ff_word(bytes)
}

fn find_ff_word(bytes: &[u8]) -> usize {
    let (words, tail) = bytes.as_chunks::<8>();
    for (i, &word) in words.iter().enumerate() {
        let inverted = !u64::from_le_bytes(word);
        let found =
            inverted.wrapping_sub(0x0101_0101_0101_0101) & !inverted & 0x8080_8080_8080_8080;
        // Borrows carry up, so the lowest flagged lane is a real match.
        if found != 0 {
            return i * 8 + found.trailing_zeros() as usize / 8;
        }
    }
    words.len() * 8 + tail.iter().position(|&v| v == 0xff).unwrap_or(tail.len())
}

/// Emit complete groups of 32 pixels from one half-width chroma row pair.
#[inline(always)]
pub(crate) fn ycbcr420(
    luma: &[u8],
    cb: [&[u8]; 2],
    cr: [&[u8]; 2],
    weights: [i32; 2],
    out: &mut Vec<u8>,
) -> usize {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if luma.len() >= 32 && !portable_forced() && std::is_x86_feature_detected!("avx2") {
        let width = luma.len() / 32 * 32;
        assert!(cb.iter().chain(&cr).all(|row| row.len() >= width / 2));
        let bytes = width * 3;
        let old_len = out.len();
        out.reserve(bytes);
        let dest = out.spare_capacity_mut()[..bytes].as_mut_ptr().cast();
        // SAFETY: AVX2 is available and every complete group reads 32 luma
        // and 16 chroma samples per row, with clamped chroma neighbors.
        // The kernel initializes exactly `bytes` bytes of spare capacity.
        #[allow(unsafe_code)]
        unsafe {
            x86::ycbcr420(&luma[..width], cb, cr, weights, dest);
            out.set_len(old_len + bytes);
        }
        return width;
    }
    let _ = (luma, cb, cr, weights, out);
    0
}

/// The 8-bit float IDCT with explicit AVX2 operations, when available.
/// Returns `false` (writing nothing) without AVX2. `out` holds 8 rows of 8
/// bytes, `stride` apart.
#[inline(always)]
pub(crate) fn idct8(block: &[i16; 64], quant: &[f32; 64], out: &mut [u8], stride: usize) -> bool {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if !portable_forced() && std::is_x86_feature_detected!("avx2") {
        assert!(
            stride
                .checked_mul(7)
                .and_then(|n| n.checked_add(8))
                .is_some_and(|span| span <= out.len())
        );
        // SAFETY: AVX2 is available, and the check bounds the last and
        // all earlier 8-byte row stores within the mutable slice.
        #[allow(unsafe_code)]
        unsafe {
            x86::idct8(block, quant, out.as_mut_ptr(), stride)
        };
        return true;
    }
    let _ = (block, quant, out, stride);
    false
}

/// Exact Q20 8-bit FDCT + quantization from 8 strided byte rows via AVX2.
/// Returns `false` (writing nothing) without AVX2.
#[inline(always)]
pub(crate) fn fdct8_strided(
    src: &[u8],
    stride: usize,
    quant: &crate::transform::FdctQuant,
    out: &mut [i16; 64],
) -> bool {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if !portable_forced() && std::is_x86_feature_detected!("avx2") {
        assert!(
            stride
                .checked_mul(7)
                .and_then(|n| n.checked_add(8))
                .is_some_and(|span| span <= src.len())
        );
        // SAFETY: AVX2 is available and all eight 8-byte row loads lie inside `src`.
        #[allow(unsafe_code)]
        unsafe {
            x86::fdct8_strided(src.as_ptr(), stride, quant, out);
        }
        return true;
    }
    let _ = (src, stride, quant, out);
    false
}

/// Exact Q20 12-bit FDCT + quantization from 8 strided u16 rows via AVX2.
/// Returns `false` (writing nothing) without AVX2.
#[inline(always)]
pub(crate) fn fdct12_strided(
    src: &[u16],
    stride: usize,
    quant: &crate::transform::FdctQuant,
    out: &mut [i16; 64],
) -> bool {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if !portable_forced() && std::is_x86_feature_detected!("avx2") {
        assert!(
            stride
                .checked_mul(7)
                .and_then(|n| n.checked_add(8))
                .is_some_and(|span| span <= src.len())
        );
        // SAFETY: AVX2 is available and all eight 8-u16 row loads lie inside `src`.
        #[allow(unsafe_code)]
        unsafe {
            x86::fdct12_strided(src.as_ptr(), stride, quant, out);
        }
        return true;
    }
    let _ = (src, stride, quant, out);
    false
}

/// Convert complete 16-pixel groups of interleaved 8-bit RGB to planar Y, Cb, Cr
/// matching the exact Q16 integer JFIF matrix. Returns pixels converted.
#[inline(always)]
pub(crate) fn rgb_to_ycbcr_row(rgb: &[u8], y: &mut [u8], cb: &mut [u8], cr: &mut [u8]) -> usize {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if !portable_forced() && std::is_x86_feature_detected!("avx2") {
        let pixels = (rgb.len() / 3).min(y.len()).min(cb.len()).min(cr.len()) / 16 * 16;
        if pixels != 0 {
            // SAFETY: AVX2 is available and all slice bounds cover `pixels`.
            #[allow(unsafe_code)]
            unsafe {
                x86::rgb_to_ycbcr_row(
                    rgb.as_ptr(),
                    y.as_mut_ptr(),
                    cb.as_mut_ptr(),
                    cr.as_mut_ptr(),
                    pixels,
                );
            }
            return pixels;
        }
    }
    let _ = (rgb, y, cb, cr);
    0
}

/// Split complete 16-pixel groups of interleaved 8-bit RGB into planar R, G, B.
/// Returns pixels converted.
#[inline(always)]
pub(crate) fn rgb_deinterleave_row(rgb: &[u8], r: &mut [u8], g: &mut [u8], b: &mut [u8]) -> usize {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if !portable_forced() && std::is_x86_feature_detected!("avx2") {
        let pixels = (rgb.len() / 3).min(r.len()).min(g.len()).min(b.len()) / 16 * 16;
        if pixels != 0 {
            // SAFETY: AVX2 is available and all slice bounds cover `pixels`.
            #[allow(unsafe_code)]
            unsafe {
                x86::rgb_deinterleave_row(
                    rgb.as_ptr(),
                    r.as_mut_ptr(),
                    g.as_mut_ptr(),
                    b.as_mut_ptr(),
                    pixels,
                );
            }
            return pixels;
        }
    }
    let _ = (rgb, r, g, b);
    0
}

/// Exact rounded 2x2 box downsample: `((t0 + t1 + b0 + b1) + 2) >> 2`.
/// Processes complete 16-output-pixel groups and returns output count written.
#[inline(always)]
pub(crate) fn downsample_2x2_row(top: &[u8], bottom: &[u8], dst: &mut [u8]) -> usize {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if !portable_forced() && std::is_x86_feature_detected!("avx2") {
        let count = (top.len().min(bottom.len()) / 2).min(dst.len()) / 16 * 16;
        if count != 0 {
            // SAFETY: AVX2 is available; `top`/`bottom` hold `2 * count` and `dst` holds `count`.
            #[allow(unsafe_code)]
            unsafe {
                x86::downsample_2x2_row(top.as_ptr(), bottom.as_ptr(), dst.as_mut_ptr(), count);
            }
            return count;
        }
    }
    let _ = (top, bottom, dst);
    0
}

/// Exact rounded 2x1 horizontal box downsample: `(s0 + s1 + 1) >> 1`.
/// Processes complete 16-output-pixel groups and returns output count written.
#[inline(always)]
pub(crate) fn downsample_2x1_row(src: &[u8], dst: &mut [u8]) -> usize {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if !portable_forced() && std::is_x86_feature_detected!("avx2") {
        let count = (src.len() / 2).min(dst.len()) / 16 * 16;
        if count != 0 {
            // SAFETY: AVX2 is available; `src` holds `2 * count` and `dst` holds `count`.
            #[allow(unsafe_code)]
            unsafe {
                x86::downsample_2x1_row(src.as_ptr(), dst.as_mut_ptr(), count);
            }
            return count;
        }
    }
    let _ = (src, dst);
    0
}

/// Exact rounded 1x2 vertical box downsample: `(top + bottom + 1) >> 1`.
/// Processes complete 32-output-pixel groups and returns output count written.
#[inline(always)]
pub(crate) fn downsample_1x2_row(top: &[u8], bottom: &[u8], dst: &mut [u8]) -> usize {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if !portable_forced() && std::is_x86_feature_detected!("avx2") {
        let count = top.len().min(bottom.len()).min(dst.len()) / 32 * 32;
        if count != 0 {
            // SAFETY: AVX2 is available and all three slices hold `count` bytes.
            #[allow(unsafe_code)]
            unsafe {
                x86::downsample_1x2_row(top.as_ptr(), bottom.as_ptr(), dst.as_mut_ptr(), count);
            }
            return count;
        }
    }
    let _ = (top, bottom, dst);
    0
}

/// Returns a 64-bit bitmask where bit `k` (`1..=63`) is `1` iff
/// `block[crate::ZIGZAG[k]] != 0`. Bit 0 (DC) is always 0.
#[inline(always)]
pub(crate) fn ac_nonzero_mask(block: &[i16; 64]) -> u64 {
    #[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
    if !portable_forced() && std::is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 is available and `block` contains 64 `i16` values (128 bytes).
        #[allow(unsafe_code)]
        return unsafe { x86::ac_nonzero_mask(block) };
    }
    ac_nonzero_mask_scalar(block)
}

fn ac_nonzero_mask_scalar(block: &[i16; 64]) -> u64 {
    let mut mask = 0u64;
    for k in 1..64 {
        mask |= u64::from(block[crate::ZIGZAG[k]] != 0) << k;
    }
    mask
}

#[cfg(all(target_arch = "x86_64", not(deadlib_image_jpeg_portable)))]
#[allow(unsafe_code)]
mod x86 {
    use crate::transform::{C2, C2_MINUS_C6, C2_PLUS_C6, R2};
    use std::arch::x86_64::*;

    const RGB_SHUFFLES: [[[i8; 16]; 3]; 3] = {
        let mut masks = [[[-128; 16]; 3]; 3];
        let mut i = 0;
        while i < 48 {
            masks[i / 16][i % 3][i % 16] = (i / 3) as i8;
            i += 1;
        }
        masks
    };

    const RGB_DEINTERLEAVE: [[[i8; 16]; 3]; 3] = {
        let mut masks = [[[-128i8; 16]; 3]; 3];
        let mut p = 0;
        while p < 16 {
            let mut c = 0;
            while c < 3 {
                let byte_idx = p * 3 + c;
                masks[c][byte_idx / 16][p] = (byte_idx % 16) as i8;
                c += 1;
            }
            p += 1;
        }
        masks
    };

    const ZZ_MASKS_LO: [[i8; 32]; 4] = {
        let mut masks = [[-128i8; 32]; 4];
        let mut k = 1;
        while k < 32 {
            let nat = crate::ZIGZAG[k];
            masks[nat / 16][k] = (nat % 16) as i8;
            k += 1;
        }
        masks
    };

    const ZZ_MASKS_HI: [[i8; 32]; 4] = {
        let mut masks = [[-128i8; 32]; 4];
        let mut k = 32;
        while k < 64 {
            let nat = crate::ZIGZAG[k];
            masks[nat / 16][k - 32] = (nat % 16) as i8;
            k += 1;
        }
        masks
    };

    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn neighbors(row: &[u8], x: usize) -> [__m128i; 3] {
        // SAFETY: the caller checks that x..x+16 is inside all chroma rows.
        // The end lanes clamp when an adjacent load would cross an edge.
        unsafe {
            let p = row.as_ptr().add(x);
            let center = _mm_loadu_si128(p.cast());
            let left = if x == 0 {
                _mm_shuffle_epi8(
                    center,
                    _mm_setr_epi8(0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14),
                )
            } else {
                _mm_loadu_si128(p.sub(1).cast())
            };
            let right = if x + 16 == row.len() {
                _mm_shuffle_epi8(
                    center,
                    _mm_setr_epi8(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 15),
                )
            } else {
                _mm_loadu_si128(p.add(1).cast())
            };
            [left, center, right]
        }
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn upsample(rows: [&[u8]; 2], x: usize, weights: __m256i) -> [__m256i; 2] {
        // SAFETY: the group bounds are checked before running the kernel.
        let [top, bottom] = unsafe { [neighbors(rows[0], x), neighbors(rows[1], x)] };
        let [left, center, right] = core::array::from_fn(|i| {
            let low = _mm_unpacklo_epi8(top[i], bottom[i]);
            let high = _mm_unpackhi_epi8(top[i], bottom[i]);
            _mm256_maddubs_epi16(_mm256_set_m128i(high, low), weights)
        });
        // Keep the same one-rounding rule as the scalar bilinear path.
        let middle = _mm256_add_epi16(
            _mm256_add_epi16(center, _mm256_slli_epi16::<1>(center)),
            _mm256_set1_epi16(8),
        );
        let even = _mm256_srli_epi16::<4>(_mm256_add_epi16(left, middle));
        let odd = _mm256_srli_epi16::<4>(_mm256_add_epi16(middle, right));
        let lower = _mm256_unpacklo_epi16(even, odd);
        let upper = _mm256_unpackhi_epi16(even, odd);
        [
            _mm256_permute2x128_si256::<0x20>(lower, upper),
            _mm256_permute2x128_si256::<0x31>(lower, upper),
        ]
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn pack_channel(samples: __m256i) -> __m128i {
        _mm_packus_epi16(
            _mm256_castsi256_si128(samples),
            _mm256_extracti128_si256::<1>(samples),
        )
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn write_rgb(y: __m128i, cb: __m256i, cr: __m256i, dest: *mut u8) {
        let y = _mm256_cvtepu8_epi16(y);
        let center = _mm256_set1_epi16(128);
        let one = _mm256_set1_epi16(1);
        let cb = _mm256_sub_epi16(cb, center);
        let cr = _mm256_sub_epi16(cr, center);
        let cb2 = _mm256_slli_epi16::<1>(cb);
        let cr2 = _mm256_slli_epi16::<1>(cr);
        let red = _mm256_add_epi16(
            _mm256_add_epi16(y, cr),
            _mm256_srai_epi16::<1>(_mm256_add_epi16(
                _mm256_mulhi_epi16(cr2, _mm256_set1_epi16(26345)),
                one,
            )),
        );
        let blue = _mm256_add_epi16(
            _mm256_add_epi16(y, cb2),
            _mm256_srai_epi16::<1>(_mm256_add_epi16(
                _mm256_mulhi_epi16(cb2, _mm256_set1_epi16(-14942)),
                one,
            )),
        );
        let green_matrix = _mm256_set1_epi32((18734i32 << 16) | ((-22554i16) as u16 as i32));
        let bias = _mm256_set1_epi32(32768);
        let low = _mm256_madd_epi16(_mm256_unpacklo_epi16(cb, cr), green_matrix);
        let high = _mm256_madd_epi16(_mm256_unpackhi_epi16(cb, cr), green_matrix);
        let g = _mm256_packs_epi32(
            _mm256_srai_epi32::<16>(_mm256_add_epi32(low, bias)),
            _mm256_srai_epi32::<16>(_mm256_add_epi32(high, bias)),
        );
        let green = _mm256_add_epi16(_mm256_sub_epi16(y, cr), g);
        let (red, green, blue) = (pack_channel(red), pack_channel(green), pack_channel(blue));
        for (i, masks) in RGB_SHUFFLES.iter().enumerate() {
            // SAFETY: each mask is 16 bytes and dest holds 48 output bytes.
            unsafe {
                let red = _mm_shuffle_epi8(red, _mm_loadu_si128(masks[0].as_ptr().cast()));
                let green = _mm_shuffle_epi8(green, _mm_loadu_si128(masks[1].as_ptr().cast()));
                let blue = _mm_shuffle_epi8(blue, _mm_loadu_si128(masks[2].as_ptr().cast()));
                let packed = _mm_or_si128(_mm_or_si128(red, green), blue);
                _mm_storeu_si128(dest.add(i * 16).cast(), packed);
            }
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn ycbcr420(
        luma: &[u8],
        cb: [&[u8]; 2],
        cr: [&[u8]; 2],
        weights: [i32; 2],
        dest: *mut u8,
    ) {
        let weights = _mm256_set1_epi16((weights[0] | weights[1] << 8) as i16);
        for (i, mono) in luma.as_chunks::<32>().0.iter().enumerate() {
            // SAFETY: the wrapper supplies complete luma groups and enough
            // chroma and destination storage for each of those groups.
            unsafe {
                let [cb_low, cb_high] = upsample(cb, i * 16, weights);
                let [cr_low, cr_high] = upsample(cr, i * 16, weights);
                let y_low = _mm_loadu_si128(mono.as_ptr().cast());
                let y_high = _mm_loadu_si128(mono.as_ptr().add(16).cast());
                write_rgb(y_low, cb_low, cr_low, dest.add(i * 96));
                write_rgb(y_high, cb_high, cr_high, dest.add(i * 96 + 48));
            }
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn find_ff(bytes: &[u8]) -> usize {
        let (chunks, tail) = bytes.as_chunks::<32>();
        let ff = _mm256_set1_epi8(-1);
        for (i, chunk) in chunks.iter().enumerate() {
            // SAFETY: each chunk contains 32 readable bytes.
            let block = unsafe { _mm256_loadu_si256(chunk.as_ptr().cast()) };
            let matches = _mm256_movemask_epi8(_mm256_cmpeq_epi8(block, ff)) as u32;
            if matches != 0 {
                return i * 32 + matches.trailing_zeros() as usize;
            }
        }
        chunks.len() * 32 + super::find_ff_word(tail)
    }

    /// One jidctflt pass over eight lanes, in the portable operation order.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn aan(x: [__m256; 8], c: [__m256; 4]) -> [__m256; 8] {
        let [r2, c2, c2_minus_c6, c2_plus_c6] = c;
        let tmp10 = _mm256_add_ps(x[0], x[4]);
        let tmp11 = _mm256_sub_ps(x[0], x[4]);
        let tmp13 = _mm256_add_ps(x[2], x[6]);
        let tmp12 = _mm256_sub_ps(_mm256_mul_ps(_mm256_sub_ps(x[2], x[6]), r2), tmp13);
        let tmp0 = _mm256_add_ps(tmp10, tmp13);
        let tmp3 = _mm256_sub_ps(tmp10, tmp13);
        let tmp1 = _mm256_add_ps(tmp11, tmp12);
        let tmp2 = _mm256_sub_ps(tmp11, tmp12);
        let z13 = _mm256_add_ps(x[5], x[3]);
        let z10 = _mm256_sub_ps(x[5], x[3]);
        let z11 = _mm256_add_ps(x[1], x[7]);
        let z12 = _mm256_sub_ps(x[1], x[7]);
        let tmp7 = _mm256_add_ps(z11, z13);
        let tmp11 = _mm256_mul_ps(_mm256_sub_ps(z11, z13), r2);
        let z5 = _mm256_mul_ps(_mm256_add_ps(z10, z12), c2);
        let tmp10 = _mm256_sub_ps(z5, _mm256_mul_ps(z12, c2_minus_c6));
        let tmp12 = _mm256_sub_ps(z5, _mm256_mul_ps(z10, c2_plus_c6));
        let tmp6 = _mm256_sub_ps(tmp12, tmp7);
        let tmp5 = _mm256_sub_ps(tmp11, tmp6);
        let tmp4 = _mm256_sub_ps(tmp10, tmp5);
        [
            _mm256_add_ps(tmp0, tmp7),
            _mm256_add_ps(tmp1, tmp6),
            _mm256_add_ps(tmp2, tmp5),
            _mm256_add_ps(tmp3, tmp4),
            _mm256_sub_ps(tmp3, tmp4),
            _mm256_sub_ps(tmp2, tmp5),
            _mm256_sub_ps(tmp1, tmp6),
            _mm256_sub_ps(tmp0, tmp7),
        ]
    }

    /// The AAN pass when the four upper frequencies are zero.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn aan_half(x: [__m256; 4], c: [__m256; 4]) -> [__m256; 8] {
        let [r2, c2, c2_minus_c6, c2_plus_c6] = c;
        let even = _mm256_sub_ps(_mm256_mul_ps(x[2], r2), x[2]);
        let tmp0 = _mm256_add_ps(x[0], x[2]);
        let tmp3 = _mm256_sub_ps(x[0], x[2]);
        let tmp1 = _mm256_add_ps(x[0], even);
        let tmp2 = _mm256_sub_ps(x[0], even);
        let diff = _mm256_sub_ps(x[1], x[3]);
        let tmp7 = _mm256_add_ps(x[1], x[3]);
        let tmp11 = _mm256_mul_ps(diff, r2);
        let z5 = _mm256_mul_ps(diff, c2);
        let tmp10 = _mm256_sub_ps(z5, _mm256_mul_ps(x[1], c2_minus_c6));
        let tmp12 = _mm256_add_ps(z5, _mm256_mul_ps(x[3], c2_plus_c6));
        let tmp6 = _mm256_sub_ps(tmp12, tmp7);
        let tmp5 = _mm256_sub_ps(tmp11, tmp6);
        let tmp4 = _mm256_sub_ps(tmp10, tmp5);
        [
            _mm256_add_ps(tmp0, tmp7),
            _mm256_add_ps(tmp1, tmp6),
            _mm256_add_ps(tmp2, tmp5),
            _mm256_add_ps(tmp3, tmp4),
            _mm256_sub_ps(tmp3, tmp4),
            _mm256_sub_ps(tmp2, tmp5),
            _mm256_sub_ps(tmp1, tmp6),
            _mm256_sub_ps(tmp0, tmp7),
        ]
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn quarter_support(block: &[i16; 64]) -> bool {
        let (words, _) = block.as_chunks::<16>();
        // SAFETY: each pointer addresses a full 32-byte chunk in the block.
        let [a, b, c, d] = unsafe {
            [
                _mm256_loadu_si256(words[0].as_ptr().cast()),
                _mm256_loadu_si256(words[1].as_ptr().cast()),
                _mm256_loadu_si256(words[2].as_ptr().cast()),
                _mm256_loadu_si256(words[3].as_ptr().cast()),
            ]
        };
        let upper = _mm256_or_si256(a, b);
        let right = _mm256_and_si256(upper, _mm256_setr_epi64x(0, -1, 0, -1));
        let outside = _mm256_or_si256(right, _mm256_or_si256(c, d));
        _mm256_testz_si256(outside, outside) != 0
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn dequantize<const ROWS: usize>(block: &[i16; 64], quant: &[f32; 64]) -> [__m256; ROWS] {
        assert!(ROWS <= 8);
        let mut x = [_mm256_setzero_ps(); ROWS];
        for (v, row) in x.iter_mut().enumerate() {
            // SAFETY: rows 0..ROWS of 8 i16 / 8 f32 lie inside both arrays.
            let (coefficients, q) = unsafe {
                (
                    _mm_loadu_si128(block.as_ptr().add(v * 8).cast()),
                    _mm256_loadu_ps(quant.as_ptr().add(v * 8)),
                )
            };
            *row = _mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(coefficients)), q);
        }
        x
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn transpose(r: [__m256; 8]) -> [__m256; 8] {
        let t0 = _mm256_unpacklo_ps(r[0], r[1]);
        let t1 = _mm256_unpackhi_ps(r[0], r[1]);
        let t2 = _mm256_unpacklo_ps(r[2], r[3]);
        let t3 = _mm256_unpackhi_ps(r[2], r[3]);
        let t4 = _mm256_unpacklo_ps(r[4], r[5]);
        let t5 = _mm256_unpackhi_ps(r[4], r[5]);
        let t6 = _mm256_unpacklo_ps(r[6], r[7]);
        let t7 = _mm256_unpackhi_ps(r[6], r[7]);
        let u0 = _mm256_shuffle_ps::<0x44>(t0, t2);
        let u1 = _mm256_shuffle_ps::<0xee>(t0, t2);
        let u2 = _mm256_shuffle_ps::<0x44>(t1, t3);
        let u3 = _mm256_shuffle_ps::<0xee>(t1, t3);
        let u4 = _mm256_shuffle_ps::<0x44>(t4, t6);
        let u5 = _mm256_shuffle_ps::<0xee>(t4, t6);
        let u6 = _mm256_shuffle_ps::<0x44>(t5, t7);
        let u7 = _mm256_shuffle_ps::<0xee>(t5, t7);
        [
            _mm256_permute2f128_ps::<0x20>(u0, u4),
            _mm256_permute2f128_ps::<0x20>(u1, u5),
            _mm256_permute2f128_ps::<0x20>(u2, u6),
            _mm256_permute2f128_ps::<0x20>(u3, u7),
            _mm256_permute2f128_ps::<0x31>(u0, u4),
            _mm256_permute2f128_ps::<0x31>(u1, u5),
            _mm256_permute2f128_ps::<0x31>(u2, u6),
            _mm256_permute2f128_ps::<0x31>(u3, u7),
        ]
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn idct8(block: &[i16; 64], quant: &[f32; 64], out: *mut u8, stride: usize) {
        #[allow(clippy::redundant_closure)] // target-feature fns are not `Fn`
        let c = [R2, C2, C2_MINUS_C6, C2_PLUS_C6].map(|v| _mm256_set1_ps(v));
        let bias = _mm256_set1_ps(128.5);
        // Columns first (lanes are columns), then rows as transposed lanes.
        let rows = if quarter_support(block) {
            let work = transpose(aan_half(dequantize::<4>(block, quant), c));
            let left = [_mm256_add_ps(work[0], bias), work[1], work[2], work[3]];
            transpose(aan_half(left, c))
        } else {
            let mut work = transpose(aan(dequantize::<8>(block, quant), c));
            work[0] = _mm256_add_ps(work[0], bias);
            transpose(aan(work, c))
        };
        let high = _mm256_set1_ps(255.0);
        // The unsigned pack clips negatives after signed saturation. Clip
        // positives before float-to-int conversion to handle large samples.
        let ints = rows.map(|r| _mm256_cvttps_epi32(_mm256_min_ps(r, high)));
        let pairs: [__m256i; 4] =
            core::array::from_fn(|i| _mm256_packs_epi32(ints[2 * i], ints[2 * i + 1]));
        // Both packs act within each 128-bit lane. The first lane has the
        // first four pixels of each row, and the second has the last four.
        let order = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);
        let bytes = [
            _mm256_permutevar8x32_epi32(_mm256_packus_epi16(pairs[0], pairs[1]), order),
            _mm256_permutevar8x32_epi32(_mm256_packus_epi16(pairs[2], pairs[3]), order),
        ];
        for (i, half) in bytes.into_iter().enumerate() {
            let low = _mm256_castsi256_si128(half);
            let high = _mm256_extracti128_si256::<1>(half);
            // SAFETY: every destination is an eight-byte row within the
            // caller's checked output span. The stores allow unaligned rows.
            unsafe {
                let row = out.add(i * 4 * stride);
                _mm_storel_epi64(row.cast(), low);
                _mm_storel_epi64(row.add(stride).cast(), _mm_srli_si128::<8>(low));
                _mm_storel_epi64(row.add(2 * stride).cast(), high);
                _mm_storel_epi64(row.add(3 * stride).cast(), _mm_srli_si128::<8>(high));
            }
        }
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn transpose_i32(r: [__m256i; 8]) -> [__m256i; 8] {
        let f = transpose(r.map(|v| _mm256_castsi256_ps(v)));
        f.map(|v| _mm256_castps_si256(v))
    }

    /// Evaluate 8 parallel Q20 1D transforms across 8 lanes in `i64`, splitting
    /// even (`0,2,4,6`) and odd (`1,3,5,7`) lanes for zero-shuffle `_mm256_mul_epi32`.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn forward_8_i64(t: [__m256i; 8]) -> [(__m256i, __m256i); 8] {
        let p0 = _mm256_add_epi32(t[0], t[7]);
        let p1 = _mm256_add_epi32(t[1], t[6]);
        let p2 = _mm256_add_epi32(t[2], t[5]);
        let p3 = _mm256_add_epi32(t[3], t[4]);
        let m0 = _mm256_sub_epi32(t[0], t[7]);
        let m1 = _mm256_sub_epi32(t[1], t[6]);
        let m2 = _mm256_sub_epi32(t[2], t[5]);
        let m3 = _mm256_sub_epi32(t[3], t[4]);

        let s03 = _mm256_add_epi32(p0, p3);
        let s12 = _mm256_add_epi32(p1, p2);
        let e0 = _mm256_add_epi32(s03, s12);
        let e4 = _mm256_sub_epi32(s03, s12);
        let d03 = _mm256_sub_epi32(p0, p3);
        let d12 = _mm256_sub_epi32(p1, p2);

        let c370 = _mm256_set1_epi32(370_728);
        let c484 = _mm256_set1_epi32(484_379);
        let c200 = _mm256_set1_epi32(200_636);
        let c514 = _mm256_set1_epi32(514_214);
        let c435 = _mm256_set1_epi32(435_930);
        let c291 = _mm256_set1_epi32(291_279);
        let c102 = _mm256_set1_epi32(102_284);

        let e0_o = _mm256_srli_epi64::<32>(e0);
        let e4_o = _mm256_srli_epi64::<32>(e4);
        let d03_o = _mm256_srli_epi64::<32>(d03);
        let d12_o = _mm256_srli_epi64::<32>(d12);
        let m0_o = _mm256_srli_epi64::<32>(m0);
        let m1_o = _mm256_srli_epi64::<32>(m1);
        let m2_o = _mm256_srli_epi64::<32>(m2);
        let m3_o = _mm256_srli_epi64::<32>(m3);

        let v0_e = _mm256_mul_epi32(e0, c370);
        let v0_o = _mm256_mul_epi32(e0_o, c370);

        let v4_e = _mm256_mul_epi32(e4, c370);
        let v4_o = _mm256_mul_epi32(e4_o, c370);

        let v2_e = _mm256_add_epi64(_mm256_mul_epi32(d03, c484), _mm256_mul_epi32(d12, c200));
        let v2_o = _mm256_add_epi64(_mm256_mul_epi32(d03_o, c484), _mm256_mul_epi32(d12_o, c200));

        let v6_e = _mm256_sub_epi64(_mm256_mul_epi32(d03, c200), _mm256_mul_epi32(d12, c484));
        let v6_o = _mm256_sub_epi64(_mm256_mul_epi32(d03_o, c200), _mm256_mul_epi32(d12_o, c484));

        let v1_e = _mm256_add_epi64(
            _mm256_add_epi64(_mm256_mul_epi32(m0, c514), _mm256_mul_epi32(m1, c435)),
            _mm256_add_epi64(_mm256_mul_epi32(m2, c291), _mm256_mul_epi32(m3, c102)),
        );
        let v1_o = _mm256_add_epi64(
            _mm256_add_epi64(_mm256_mul_epi32(m0_o, c514), _mm256_mul_epi32(m1_o, c435)),
            _mm256_add_epi64(_mm256_mul_epi32(m2_o, c291), _mm256_mul_epi32(m3_o, c102)),
        );

        let v3_e = _mm256_sub_epi64(
            _mm256_sub_epi64(_mm256_mul_epi32(m0, c435), _mm256_mul_epi32(m1, c102)),
            _mm256_add_epi64(_mm256_mul_epi32(m2, c514), _mm256_mul_epi32(m3, c291)),
        );
        let v3_o = _mm256_sub_epi64(
            _mm256_sub_epi64(_mm256_mul_epi32(m0_o, c435), _mm256_mul_epi32(m1_o, c102)),
            _mm256_add_epi64(_mm256_mul_epi32(m2_o, c514), _mm256_mul_epi32(m3_o, c291)),
        );

        let v5_e = _mm256_add_epi64(
            _mm256_sub_epi64(_mm256_mul_epi32(m0, c291), _mm256_mul_epi32(m1, c514)),
            _mm256_add_epi64(_mm256_mul_epi32(m2, c102), _mm256_mul_epi32(m3, c435)),
        );
        let v5_o = _mm256_add_epi64(
            _mm256_sub_epi64(_mm256_mul_epi32(m0_o, c291), _mm256_mul_epi32(m1_o, c514)),
            _mm256_add_epi64(_mm256_mul_epi32(m2_o, c102), _mm256_mul_epi32(m3_o, c435)),
        );

        let v7_e = _mm256_sub_epi64(
            _mm256_add_epi64(_mm256_mul_epi32(m0, c102), _mm256_mul_epi32(m2, c435)),
            _mm256_add_epi64(_mm256_mul_epi32(m1, c291), _mm256_mul_epi32(m3, c514)),
        );
        let v7_o = _mm256_sub_epi64(
            _mm256_add_epi64(_mm256_mul_epi32(m0_o, c102), _mm256_mul_epi32(m2_o, c435)),
            _mm256_add_epi64(_mm256_mul_epi32(m1_o, c291), _mm256_mul_epi32(m3_o, c514)),
        );

        [
            (v0_e, v0_o),
            (v1_e, v1_o),
            (v2_e, v2_o),
            (v3_e, v3_o),
            (v4_e, v4_o),
            (v5_e, v5_o),
            (v6_e, v6_o),
            (v7_e, v7_o),
        ]
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn quantize_4_i64(sum: __m256i, q: __m256i, recip: __m256i, zero: __m256i) -> __m256i {
        let neg = _mm256_cmpgt_epi64(zero, sum);
        let abs = _mm256_sub_epi64(_mm256_xor_si256(sum, neg), neg);
        let a = _mm256_srli_epi64::<23>(abs);
        let a_plus_q = _mm256_add_epi64(a, q);
        let quot = _mm256_srli_epi64::<32>(_mm256_mul_epu32(a_plus_q, recip));
        _mm256_sub_epi64(_mm256_xor_si256(quot, neg), neg)
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn finish_pass2_and_store(
        t: [__m256i; 8],
        quant: &crate::transform::FdctQuant,
        out: &mut [i16; 64],
    ) {
        let sums = forward_8_i64(t);
        let zero = _mm256_setzero_si256();
        let mut rows = [zero; 8];
        for v in 0..8 {
            // SAFETY: each row of `FdctQuant` holds four `u64`s (32 bytes).
            let (qe, qo, re, ro) = unsafe {
                (
                    _mm256_loadu_si256(quant.q_even[v].as_ptr().cast()),
                    _mm256_loadu_si256(quant.q_odd[v].as_ptr().cast()),
                    _mm256_loadu_si256(quant.recip_even[v].as_ptr().cast()),
                    _mm256_loadu_si256(quant.recip_odd[v].as_ptr().cast()),
                )
            };
            let even = quantize_4_i64(sums[v].0, qe, re, zero);
            let odd = quantize_4_i64(sums[v].1, qo, ro, zero);
            rows[v] = _mm256_blend_epi32::<0xAA>(even, _mm256_slli_epi64::<32>(odd));
        }
        let dst = out.as_mut_ptr();
        for pair in 0..4 {
            let packed = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi32(
                rows[pair * 2],
                rows[pair * 2 + 1],
            ));
            // SAFETY: `pair * 16..pair * 16 + 16` lies inside `[i16; 64]`.
            unsafe {
                _mm256_storeu_si256(dst.add(pair * 16).cast(), packed);
            }
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn fdct8_strided(
        src: *const u8,
        stride: usize,
        quant: &crate::transform::FdctQuant,
        out: &mut [i16; 64],
    ) {
        // SAFETY: caller checked `7 * stride + 8 <= src.len()`.
        let (r0, r1, r2, r3, r4, r5, r6, r7, first_byte) = unsafe {
            (
                _mm_loadl_epi64(src.cast()),
                _mm_loadl_epi64(src.add(stride).cast()),
                _mm_loadl_epi64(src.add(2 * stride).cast()),
                _mm_loadl_epi64(src.add(3 * stride).cast()),
                _mm_loadl_epi64(src.add(4 * stride).cast()),
                _mm_loadl_epi64(src.add(5 * stride).cast()),
                _mm_loadl_epi64(src.add(6 * stride).cast()),
                _mm_loadl_epi64(src.add(7 * stride).cast()),
                *src,
            )
        };
        let lo = _mm256_set_m128i(_mm_unpacklo_epi64(r2, r3), _mm_unpacklo_epi64(r0, r1));
        let hi = _mm256_set_m128i(_mm_unpacklo_epi64(r6, r7), _mm_unpacklo_epi64(r4, r5));
        let first = _mm256_set1_epi8(first_byte as i8);
        let diff = _mm256_or_si256(_mm256_xor_si256(lo, first), _mm256_xor_si256(hi, first));
        if _mm256_testz_si256(diff, diff) != 0 {
            *out = [0; 64];
            let dc = (i64::from(first_byte) - 128) * 8;
            let q = i64::from(quant.quant[0]);
            out[0] = (dc.signum() * ((dc.abs() + q / 2) / q)) as i16;
            return;
        }
        let c128 = _mm256_set1_epi32(128);
        let rows = [r0, r1, r2, r3, r4, r5, r6, r7]
            .map(|r| _mm256_sub_epi32(_mm256_cvtepu8_epi32(r), c128));
        // Pass 1 in exact 32-bit signed arithmetic (max |sum| < 2^29).
        let cols = transpose_i32(rows);
        let p0 = _mm256_add_epi32(cols[0], cols[7]);
        let p1 = _mm256_add_epi32(cols[1], cols[6]);
        let p2 = _mm256_add_epi32(cols[2], cols[5]);
        let p3 = _mm256_add_epi32(cols[3], cols[4]);
        let m0 = _mm256_sub_epi32(cols[0], cols[7]);
        let m1 = _mm256_sub_epi32(cols[1], cols[6]);
        let m2 = _mm256_sub_epi32(cols[2], cols[5]);
        let m3 = _mm256_sub_epi32(cols[3], cols[4]);

        let s03 = _mm256_add_epi32(p0, p3);
        let s12 = _mm256_add_epi32(p1, p2);
        let d03 = _mm256_sub_epi32(p0, p3);
        let d12 = _mm256_sub_epi32(p1, p2);

        let c370 = _mm256_set1_epi32(370_728);
        let c484 = _mm256_set1_epi32(484_379);
        let c200 = _mm256_set1_epi32(200_636);
        let c514 = _mm256_set1_epi32(514_214);
        let c435 = _mm256_set1_epi32(435_930);
        let c291 = _mm256_set1_epi32(291_279);
        let c102 = _mm256_set1_epi32(102_284);
        let bias = _mm256_set1_epi32(1 << 15);

        let u0 = _mm256_mullo_epi32(_mm256_add_epi32(s03, s12), c370);
        let u4 = _mm256_mullo_epi32(_mm256_sub_epi32(s03, s12), c370);
        let u2 = _mm256_add_epi32(_mm256_mullo_epi32(d03, c484), _mm256_mullo_epi32(d12, c200));
        let u6 = _mm256_sub_epi32(_mm256_mullo_epi32(d03, c200), _mm256_mullo_epi32(d12, c484));
        let u1 = _mm256_add_epi32(
            _mm256_add_epi32(_mm256_mullo_epi32(m0, c514), _mm256_mullo_epi32(m1, c435)),
            _mm256_add_epi32(_mm256_mullo_epi32(m2, c291), _mm256_mullo_epi32(m3, c102)),
        );
        let u3 = _mm256_sub_epi32(
            _mm256_sub_epi32(_mm256_mullo_epi32(m0, c435), _mm256_mullo_epi32(m1, c102)),
            _mm256_add_epi32(_mm256_mullo_epi32(m2, c514), _mm256_mullo_epi32(m3, c291)),
        );
        let u5 = _mm256_add_epi32(
            _mm256_sub_epi32(_mm256_mullo_epi32(m0, c291), _mm256_mullo_epi32(m1, c514)),
            _mm256_add_epi32(_mm256_mullo_epi32(m2, c102), _mm256_mullo_epi32(m3, c435)),
        );
        let u7 = _mm256_sub_epi32(
            _mm256_add_epi32(_mm256_mullo_epi32(m0, c102), _mm256_mullo_epi32(m2, c435)),
            _mm256_add_epi32(_mm256_mullo_epi32(m1, c291), _mm256_mullo_epi32(m3, c514)),
        );

        let tmp = [u0, u1, u2, u3, u4, u5, u6, u7]
            .map(|v| _mm256_srai_epi32::<16>(_mm256_add_epi32(v, bias)));
        let t = transpose_i32(tmp);
        // SAFETY: `finish_pass2_and_store` reads `FdctQuant` and writes `out`.
        unsafe { finish_pass2_and_store(t, quant, out) };
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn fdct12_strided(
        src: *const u16,
        stride: usize,
        quant: &crate::transform::FdctQuant,
        out: &mut [i16; 64],
    ) {
        // SAFETY: caller checked `7 * stride + 8 <= src.len()`.
        let (r0, r1, r2, r3, r4, r5, r6, r7, first_val) = unsafe {
            (
                _mm_loadu_si128(src.cast()),
                _mm_loadu_si128(src.add(stride).cast()),
                _mm_loadu_si128(src.add(2 * stride).cast()),
                _mm_loadu_si128(src.add(3 * stride).cast()),
                _mm_loadu_si128(src.add(4 * stride).cast()),
                _mm_loadu_si128(src.add(5 * stride).cast()),
                _mm_loadu_si128(src.add(6 * stride).cast()),
                _mm_loadu_si128(src.add(7 * stride).cast()),
                *src,
            )
        };
        let first = _mm256_set1_epi16(first_val as i16);
        let d0 = _mm256_xor_si256(_mm256_set_m128i(r1, r0), first);
        let d1 = _mm256_xor_si256(_mm256_set_m128i(r3, r2), first);
        let d2 = _mm256_xor_si256(_mm256_set_m128i(r5, r4), first);
        let d3 = _mm256_xor_si256(_mm256_set_m128i(r7, r6), first);
        let diff = _mm256_or_si256(_mm256_or_si256(d0, d1), _mm256_or_si256(d2, d3));
        if _mm256_testz_si256(diff, diff) != 0 {
            *out = [0; 64];
            let dc = (i64::from(first_val) - 2048) * 8;
            let q = i64::from(quant.quant[0]);
            out[0] = (dc.signum() * ((dc.abs() + q / 2) / q)) as i16;
            return;
        }
        let c2048 = _mm256_set1_epi32(2048);
        let rows = [r0, r1, r2, r3, r4, r5, r6, r7]
            .map(|r| _mm256_sub_epi32(_mm256_cvtepu16_epi32(r), c2048));
        let cols = transpose_i32(rows);
        let pass1 = forward_8_i64(cols);
        // Exact arithmetic right shift by 16 for |sum| < 2^34 using unsigned bias 2^62.
        let bias = _mm256_set1_epi64x((1i64 << 62) + (1i64 << 15));
        let unbias = _mm256_set1_epi64x(1i64 << 46);
        let mut tmp = [_mm256_setzero_si256(); 8];
        for u in 0..8 {
            let even = _mm256_sub_epi64(
                _mm256_srli_epi64::<16>(_mm256_add_epi64(pass1[u].0, bias)),
                unbias,
            );
            let odd = _mm256_sub_epi64(
                _mm256_srli_epi64::<16>(_mm256_add_epi64(pass1[u].1, bias)),
                unbias,
            );
            tmp[u] = _mm256_blend_epi32::<0xAA>(even, _mm256_slli_epi64::<32>(odd));
        }
        let t = transpose_i32(tmp);
        // SAFETY: `finish_pass2_and_store` reads `FdctQuant` and writes `out`.
        unsafe { finish_pass2_and_store(t, quant, out) };
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    unsafe fn deinterleave_rgb16(
        ptr: *const u8,
        masks: &[[__m128i; 3]; 3],
    ) -> (__m128i, __m128i, __m128i) {
        // SAFETY: caller ensures 48 readable bytes at `ptr`.
        let (v0, v1, v2) = unsafe {
            (
                _mm_loadu_si128(ptr.cast()),
                _mm_loadu_si128(ptr.add(16).cast()),
                _mm_loadu_si128(ptr.add(32).cast()),
            )
        };
        let r = _mm_or_si128(
            _mm_or_si128(
                _mm_shuffle_epi8(v0, masks[0][0]),
                _mm_shuffle_epi8(v1, masks[0][1]),
            ),
            _mm_shuffle_epi8(v2, masks[0][2]),
        );
        let g = _mm_or_si128(
            _mm_or_si128(
                _mm_shuffle_epi8(v0, masks[1][0]),
                _mm_shuffle_epi8(v1, masks[1][1]),
            ),
            _mm_shuffle_epi8(v2, masks[1][2]),
        );
        let b = _mm_or_si128(
            _mm_or_si128(
                _mm_shuffle_epi8(v0, masks[2][0]),
                _mm_shuffle_epi8(v1, masks[2][1]),
            ),
            _mm_shuffle_epi8(v2, masks[2][2]),
        );
        (r, g, b)
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn load_deinterleave_masks() -> [[__m128i; 3]; 3] {
        // SAFETY: each entry of `RGB_DEINTERLEAVE` is a 16-byte array.
        RGB_DEINTERLEAVE.map(|ch| ch.map(|m| unsafe { _mm_loadu_si128(m.as_ptr().cast()) }))
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn rgb_to_ycbcr_row(
        rgb: *const u8,
        y_dst: *mut u8,
        cb_dst: *mut u8,
        cr_dst: *mut u8,
        pixels: usize,
    ) {
        let masks = load_deinterleave_masks();
        let zero = _mm256_setzero_si256();
        let sixteen = _mm256_set1_epi16(16);
        let k_y_rg = _mm256_set1_epi32((19_235i32 << 16) | 19_595i32);
        let k_y_b1 = _mm256_set1_epi32((2_048i32 << 16) | 7_471i32);
        let k_cb_rg =
            _mm256_set1_epi32(((-21_709i16) as u16 as i32) << 16 | ((-11_059i16) as u16 as i32));
        let k_cr_gb =
            _mm256_set1_epi32(((-5_329i16) as u16 as i32) << 16 | ((-27_439i16) as u16 as i32));
        let bias_c = _mm256_set1_epi32((128 << 16) + 32_768);

        let mut i = 0usize;
        while i < pixels {
            // SAFETY: `i + 16 <= pixels`; caller verified `3 * pixels` in `rgb` and `pixels` in outputs.
            unsafe {
                let (r8, g8, b8) = deinterleave_rgb16(rgb.add(i * 3), &masks);
                let r = _mm256_cvtepu8_epi16(r8);
                let g = _mm256_cvtepu8_epi16(g8);
                let b = _mm256_cvtepu8_epi16(b8);
                let g2 = _mm256_add_epi16(g, g);

                // Y = (19595*r + 19235*(2*g) + 7471*b + 32768) >> 16
                let y_lo = _mm256_srli_epi32::<16>(_mm256_add_epi32(
                    _mm256_madd_epi16(_mm256_unpacklo_epi16(r, g2), k_y_rg),
                    _mm256_madd_epi16(_mm256_unpacklo_epi16(b, sixteen), k_y_b1),
                ));
                let y_hi = _mm256_srli_epi32::<16>(_mm256_add_epi32(
                    _mm256_madd_epi16(_mm256_unpackhi_epi16(r, g2), k_y_rg),
                    _mm256_madd_epi16(_mm256_unpackhi_epi16(b, sixteen), k_y_b1),
                ));
                let y_out = pack_channel(_mm256_packs_epi32(y_lo, y_hi));
                _mm_storeu_si128(y_dst.add(i).cast(), y_out);

                // Cb = (-11059*r - 21709*g + 32768*b + 32768 + (128<<16)) >> 16, clamped to [0, 255]
                let cb_lo = _mm256_srai_epi32::<16>(_mm256_add_epi32(
                    _mm256_add_epi32(
                        _mm256_madd_epi16(_mm256_unpacklo_epi16(r, g), k_cb_rg),
                        _mm256_slli_epi32::<15>(_mm256_unpacklo_epi16(b, zero)),
                    ),
                    bias_c,
                ));
                let cb_hi = _mm256_srai_epi32::<16>(_mm256_add_epi32(
                    _mm256_add_epi32(
                        _mm256_madd_epi16(_mm256_unpackhi_epi16(r, g), k_cb_rg),
                        _mm256_slli_epi32::<15>(_mm256_unpackhi_epi16(b, zero)),
                    ),
                    bias_c,
                ));
                let cb_out = pack_channel(_mm256_packs_epi32(cb_lo, cb_hi));
                _mm_storeu_si128(cb_dst.add(i).cast(), cb_out);

                // Cr = (32768*r - 27439*g - 5329*b + 32768 + (128<<16)) >> 16, clamped to [0, 255]
                let cr_lo = _mm256_srai_epi32::<16>(_mm256_add_epi32(
                    _mm256_add_epi32(
                        _mm256_madd_epi16(_mm256_unpacklo_epi16(g, b), k_cr_gb),
                        _mm256_slli_epi32::<15>(_mm256_unpacklo_epi16(r, zero)),
                    ),
                    bias_c,
                ));
                let cr_hi = _mm256_srai_epi32::<16>(_mm256_add_epi32(
                    _mm256_add_epi32(
                        _mm256_madd_epi16(_mm256_unpackhi_epi16(g, b), k_cr_gb),
                        _mm256_slli_epi32::<15>(_mm256_unpackhi_epi16(r, zero)),
                    ),
                    bias_c,
                ));
                let cr_out = pack_channel(_mm256_packs_epi32(cr_lo, cr_hi));
                _mm_storeu_si128(cr_dst.add(i).cast(), cr_out);
            }
            i += 16;
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn rgb_deinterleave_row(
        rgb: *const u8,
        r_dst: *mut u8,
        g_dst: *mut u8,
        b_dst: *mut u8,
        pixels: usize,
    ) {
        let masks = load_deinterleave_masks();
        let mut i = 0usize;
        while i < pixels {
            // SAFETY: `i + 16 <= pixels`; caller checked input and output bounds.
            unsafe {
                let (r8, g8, b8) = deinterleave_rgb16(rgb.add(i * 3), &masks);
                _mm_storeu_si128(r_dst.add(i).cast(), r8);
                _mm_storeu_si128(g_dst.add(i).cast(), g8);
                _mm_storeu_si128(b_dst.add(i).cast(), b8);
            }
            i += 16;
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn downsample_2x2_row(
        top: *const u8,
        bottom: *const u8,
        dst: *mut u8,
        count: usize,
    ) {
        let ones = _mm256_set1_epi8(1);
        let two = _mm256_set1_epi16(2);
        let mut i = 0usize;
        while i < count {
            // SAFETY: `2 * (i + 16) <= 2 * count` and `i + 16 <= count`.
            unsafe {
                let t = _mm256_loadu_si256(top.add(i * 2).cast());
                let b = _mm256_loadu_si256(bottom.add(i * 2).cast());
                let ts = _mm256_maddubs_epi16(t, ones);
                let bs = _mm256_maddubs_epi16(b, ones);
                let avg = _mm256_srli_epi16::<2>(_mm256_add_epi16(_mm256_add_epi16(ts, bs), two));
                _mm_storeu_si128(dst.add(i).cast(), pack_channel(avg));
            }
            i += 16;
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn downsample_2x1_row(src: *const u8, dst: *mut u8, count: usize) {
        let ones = _mm256_set1_epi8(1);
        let one = _mm256_set1_epi16(1);
        let mut i = 0usize;
        while i < count {
            // SAFETY: `2 * (i + 16) <= 2 * count` and `i + 16 <= count`.
            unsafe {
                let s = _mm256_loadu_si256(src.add(i * 2).cast());
                let ss = _mm256_maddubs_epi16(s, ones);
                let avg = _mm256_srli_epi16::<1>(_mm256_add_epi16(ss, one));
                _mm_storeu_si128(dst.add(i).cast(), pack_channel(avg));
            }
            i += 16;
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn downsample_1x2_row(
        top: *const u8,
        bottom: *const u8,
        dst: *mut u8,
        count: usize,
    ) {
        let mut i = 0usize;
        while i < count {
            // SAFETY: `i + 32 <= count`.
            unsafe {
                let t = _mm256_loadu_si256(top.add(i).cast());
                let b = _mm256_loadu_si256(bottom.add(i).cast());
                _mm256_storeu_si256(dst.add(i).cast(), _mm256_avg_epu8(t, b));
            }
            i += 32;
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn ac_nonzero_mask(block: &[i16; 64]) -> u64 {
        let ptr = block.as_ptr();
        // SAFETY: `block` has 64 `i16` elements = 128 bytes.
        let (v0, v1, v2, v3) = unsafe {
            (
                _mm256_loadu_si256(ptr.cast()),
                _mm256_loadu_si256(ptr.add(16).cast()),
                _mm256_loadu_si256(ptr.add(32).cast()),
                _mm256_loadu_si256(ptr.add(48).cast()),
            )
        };
        let drop_dc = _mm256_setr_epi16(
            0, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1,
        );
        let any = _mm256_or_si256(
            _mm256_or_si256(_mm256_and_si256(v0, drop_dc), v1),
            _mm256_or_si256(v2, v3),
        );
        if _mm256_testz_si256(any, any) != 0 {
            return 0;
        }
        let zero = _mm256_setzero_si256();
        let ones = _mm256_set1_epi8(-1);
        let nz0 = _mm256_xor_si256(_mm256_cmpeq_epi16(v0, zero), ones);
        let nz1 = _mm256_xor_si256(_mm256_cmpeq_epi16(v1, zero), ones);
        let nz2 = _mm256_xor_si256(_mm256_cmpeq_epi16(v2, zero), ones);
        let nz3 = _mm256_xor_si256(_mm256_cmpeq_epi16(v3, zero), ones);
        let lo = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi16(nz0, nz1));
        let hi = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi16(nz2, nz3));
        let c0 = _mm256_permute2x128_si256::<0x00>(lo, lo);
        let c1 = _mm256_permute2x128_si256::<0x11>(lo, lo);
        let c2 = _mm256_permute2x128_si256::<0x00>(hi, hi);
        let c3 = _mm256_permute2x128_si256::<0x11>(hi, hi);
        // SAFETY: each mask table entry is 32 bytes.
        let (zz_lo, zz_hi) = unsafe {
            let l0 = _mm256_shuffle_epi8(c0, _mm256_loadu_si256(ZZ_MASKS_LO[0].as_ptr().cast()));
            let l1 = _mm256_shuffle_epi8(c1, _mm256_loadu_si256(ZZ_MASKS_LO[1].as_ptr().cast()));
            let l2 = _mm256_shuffle_epi8(c2, _mm256_loadu_si256(ZZ_MASKS_LO[2].as_ptr().cast()));
            let l3 = _mm256_shuffle_epi8(c3, _mm256_loadu_si256(ZZ_MASKS_LO[3].as_ptr().cast()));
            let h0 = _mm256_shuffle_epi8(c0, _mm256_loadu_si256(ZZ_MASKS_HI[0].as_ptr().cast()));
            let h1 = _mm256_shuffle_epi8(c1, _mm256_loadu_si256(ZZ_MASKS_HI[1].as_ptr().cast()));
            let h2 = _mm256_shuffle_epi8(c2, _mm256_loadu_si256(ZZ_MASKS_HI[2].as_ptr().cast()));
            let h3 = _mm256_shuffle_epi8(c3, _mm256_loadu_si256(ZZ_MASKS_HI[3].as_ptr().cast()));
            (
                _mm256_or_si256(_mm256_or_si256(l0, l1), _mm256_or_si256(l2, l3)),
                _mm256_or_si256(_mm256_or_si256(h0, h1), _mm256_or_si256(h2, h3)),
            )
        };
        let m_lo = _mm256_movemask_epi8(zz_lo) as u32;
        let m_hi = _mm256_movemask_epi8(zz_hi) as u32;
        u64::from(m_lo) | (u64::from(m_hi) << 32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ac_nonzero_mask_avx2_matches_scalar_for_every_bit_and_random_blocks() {
        let zero = [0i16; 64];
        assert_eq!(ac_nonzero_mask(&zero), 0);
        // Every individual natural slot 0..64.
        for nat in 0..64 {
            let mut block = [0i16; 64];
            block[nat] = if nat % 2 == 0 { 1 } else { -32768 };
            let got = ac_nonzero_mask(&block);
            let want = portable(|| ac_nonzero_mask(&block));
            assert_eq!(got, want, "single slot nat={nat}");
        }
        // Random sparse and dense blocks.
        let mut seed = 0x1357_9bdfu32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed
        };
        for case in 0..2000 {
            let mut block = [0i16; 64];
            let density = (case % 8) + 1;
            for slot in &mut block {
                let r = next();
                if (r & 7) < density as u32 {
                    *slot = (r >> 16) as i16;
                }
            }
            let got = ac_nonzero_mask(&block);
            let want = portable(|| ac_nonzero_mask(&block));
            assert_eq!(got, want, "random case={case}");
        }
    }
}
