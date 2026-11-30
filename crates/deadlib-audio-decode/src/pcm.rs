pub(crate) enum StereoRounding {
    Nearest,
    Truncate,
}

#[inline]
pub(crate) fn write_stereo_pcm16(
    left: &[f32],
    right: &[f32],
    output: &mut [i16],
    rounding: StereoRounding,
    convert_tail: impl Fn(f32) -> i16,
) {
    debug_assert_eq!(left.len(), right.len());
    debug_assert_eq!(left.len() * 2, output.len());
    use core::arch::x86_64::*;

    let (left, right, output) = if left.len() >= 8 && std::arch::is_x86_feature_detected!("avx2") {
        let frames = left.len() & !7;
        let (left, left_tail) = left.split_at(frames);
        let (right, right_tail) = right.split_at(frames);
        let (output, output_tail) = output.split_at_mut(frames * 2);
        // SAFETY: AVX2 support was detected and all slices contain whole blocks.
        unsafe { write_stereo_avx2(left, right, output, &rounding) };
        (left_tail, right_tail, output_tail)
    } else {
        (left, right, output)
    };

    let (left_blocks, left_tail) = left.as_chunks::<4>();
    let (right_blocks, right_tail) = right.as_chunks::<4>();
    let (output_blocks, output_tail) = output.as_chunks_mut::<8>();
    // SAFETY: SSE2 is part of the x86-64 baseline. Each load and store
    // accesses one full array and permits unaligned addresses.
    unsafe {
        let scale = _mm_set1_ps(32_768.0);
        let minimum = _mm_set1_ps(-32_768.0);
        let maximum = _mm_set1_ps(32_767.0);
        let quantize = |samples| {
            let sanitized = _mm_and_ps(samples, _mm_cmpord_ps(samples, samples));
            let scaled = _mm_mul_ps(sanitized, scale);
            let clamped = _mm_max_ps(minimum, _mm_min_ps(scaled, maximum));
            match rounding {
                StereoRounding::Nearest => _mm_cvtps_epi32(clamped),
                StereoRounding::Truncate => _mm_cvttps_epi32(clamped),
            }
        };
        for ((left, right), dest) in left_blocks.iter().zip(right_blocks).zip(output_blocks) {
            let left = quantize(_mm_loadu_ps(left.as_ptr()));
            let right = quantize(_mm_loadu_ps(right.as_ptr()));
            let first = _mm_unpacklo_epi32(left, right);
            let second = _mm_unpackhi_epi32(left, right);
            _mm_storeu_si128(dest.as_mut_ptr().cast(), _mm_packs_epi32(first, second));
        }
    }
    for (pair, (&left, &right)) in output_tail
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(left_tail.iter().zip(right_tail))
    {
        *pair = [convert_tail(left), convert_tail(right)];
    }
}

#[target_feature(enable = "avx2")]
fn write_stereo_avx2(left: &[f32], right: &[f32], output: &mut [i16], rounding: &StereoRounding) {
    use core::arch::x86_64::*;
    let (left, _) = left.as_chunks::<8>();
    let (right, _) = right.as_chunks::<8>();
    let (output, _) = output.as_chunks_mut::<16>();
    // SAFETY: every load/store is one fixed-size array and allows unaligned addresses.
    unsafe {
        let scale = _mm256_set1_ps(32_768.0);
        let minimum = _mm256_set1_ps(-32_768.0);
        let maximum = _mm256_set1_ps(32_767.0);
        let quantize = |samples| {
            let sanitized = _mm256_and_ps(samples, _mm256_cmp_ps::<_CMP_ORD_Q>(samples, samples));
            let scaled = _mm256_mul_ps(sanitized, scale);
            let clamped = _mm256_max_ps(minimum, _mm256_min_ps(scaled, maximum));
            match rounding {
                StereoRounding::Nearest => _mm256_cvtps_epi32(clamped),
                StereoRounding::Truncate => _mm256_cvttps_epi32(clamped),
            }
        };
        for ((left, right), dest) in left.iter().zip(right).zip(output) {
            let left = quantize(_mm256_loadu_ps(left.as_ptr()));
            let right = quantize(_mm256_loadu_ps(right.as_ptr()));
            let first = _mm256_unpacklo_epi32(left, right);
            let second = _mm256_unpackhi_epi32(left, right);
            _mm256_storeu_si256(dest.as_mut_ptr().cast(), _mm256_packs_epi32(first, second));
        }
    }
}
