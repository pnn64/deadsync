#[cfg(any(not(target_feature = "bmi2"), test))]
use super::inflate::{Inflater, WideTables};
use super::{Bits, Error, Output};
use core::arch::x86_64::{
    __m128i, _mm_abs_epi8, _mm_add_epi8, _mm_add_epi32, _mm_cmpgt_epi8, _mm_cvtsi128_si32,
    _mm_loadu_si128, _mm_min_epu8, _mm_sad_epu8, _mm_set1_epi8, _mm_setr_epi8, _mm_setzero_si128,
    _mm_shuffle_epi8, _mm_srli_si128, _mm_sub_epi8,
};

pub(super) fn rle_block(
    writer: &mut super::Writer,
    input: &[u8],
    final_block: bool,
    checksum: &mut super::Adler32,
) -> bool {
    if input.len() < 128
        || !std::is_x86_feature_detected!("avx2")
        || !std::is_x86_feature_detected!("bmi2")
    {
        return false;
    }
    // SAFETY: These features are present. The same checked encoder is
    // compiled here with wider vector loads and variable shift instructions.
    unsafe { rle_avx2(writer, input, final_block, checksum) };
    true
}

#[target_feature(enable = "avx2,bmi2")]
unsafe fn rle_avx2(
    writer: &mut super::Writer,
    input: &[u8],
    final_block: bool,
    checksum: &mut super::Adler32,
) {
    writer.rle_block_impl(input, final_block, checksum);
}

#[inline(never)]
pub(super) fn inflate<O: Output>(
    bits: &mut Bits<'_>,
    output: O,
    written: &mut usize,
    fixed: bool,
    window: usize,
    limit: usize,
) -> Result<(), Error> {
    if std::is_x86_feature_detected!("bmi2") {
        // SAFETY: BMI2 availability is checked above. The implementation uses
        // checked slices and has no unsafe memory operations.
        unsafe { bmi2(bits, output, written, fixed, window, limit) }
    } else {
        super::inflate_sized_codes::<O, true>(bits, output, written, fixed, window, limit)
    }
}

#[target_feature(enable = "bmi2")]
unsafe fn bmi2<O: Output>(
    bits: &mut Bits<'_>,
    output: O,
    written: &mut usize,
    fixed: bool,
    window: usize,
    limit: usize,
) -> Result<(), Error> {
    super::inflate_sized_codes::<O, true>(bits, output, written, fixed, window, limit)
}

#[cfg(not(target_feature = "bmi2"))]
#[inline]
pub(super) fn wide_codes(
    inflater: &mut Inflater,
    bits: &mut Bits<'_>,
    output: &mut [u8],
    written: &mut usize,
    tables: &mut Vec<WideTables>,
) -> Result<bool, Error> {
    if std::is_x86_feature_detected!("bmi2") {
        // SAFETY: BMI2 availability is checked above. The decoder uses the
        // same checked slices on both paths.
        unsafe { wide_codes_bmi2(inflater, bits, output, written, tables) }
    } else {
        inflater.decode_wide_codes(bits, output, written, tables)
    }
}

#[cfg(any(not(target_feature = "bmi2"), test))]
#[target_feature(enable = "bmi2")]
unsafe fn wide_codes_bmi2(
    inflater: &mut Inflater,
    bits: &mut Bits<'_>,
    output: &mut [u8],
    written: &mut usize,
    tables: &mut Vec<WideTables>,
) -> Result<bool, Error> {
    inflater.decode_wide_codes(bits, output, written, tables)
}

#[cfg(test)]
#[test]
fn bmi2_window_decodes_a_literal_and_match() {
    if !std::is_x86_feature_detected!("bmi2") {
        return;
    }
    use super::FIXED_CODES;

    let (literal, n) = FIXED_CODES[b'A' as usize];
    let (length, m) = FIXED_CODES[257];
    // The length-three match has fixed distance code zero (five bits).
    // Its end-of-block code is also zero (seven bits).
    let word = u64::from(literal) | u64::from(length) << n;
    let mut input = [0; 24];
    input[..8].copy_from_slice(&word.to_le_bytes());
    let mut bits = Bits::new(&input);
    let mut inflater = Inflater::new(4).unwrap();
    let mut output = [0; 32];
    let mut written = 0;
    // SAFETY: Runtime detection above confirms BMI2.
    assert!(
        unsafe {
            wide_codes_bmi2(
                &mut inflater,
                &mut bits,
                &mut output,
                &mut written,
                &mut Vec::new(),
            )
        }
        .unwrap()
    );
    assert_eq!(&output[..written], b"AAAA");
    assert_eq!(
        bits.pos * 8 - usize::from(bits.count),
        usize::from(n + m + 12)
    );
}
#[inline]
pub(super) fn rle_literal_cost(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 32 || !std::is_x86_feature_detected!("ssse3") {
        return None;
    }
    // SAFETY: SSSE3 is available, and the kernel loads only complete arrays.
    Some(unsafe { rle_cost_ssse3(bytes) })
}

#[target_feature(enable = "ssse3")]
unsafe fn rle_cost_ssse3(bytes: &[u8]) -> usize {
    let table = _mm_setr_epi8(0, 4, 5, 6, 7, 7, 7, 7, 8, 8, 8, 8, 8, 8, 8, 8);
    let fifteen = _mm_set1_epi8(15);
    let thirty_eight = _mm_set1_epi8(38);
    let thirty_nine = _mm_set1_epi8(39);
    let zero = _mm_setzero_si128();
    let mut sum = zero;
    let (blocks, tail) = bytes.as_chunks::<16>();
    for block in blocks {
        // SAFETY: The array contains 16 initialized bytes.
        let raw = unsafe { _mm_loadu_si128(block.as_ptr().cast::<__m128i>()) };
        let magnitude = _mm_min_epu8(_mm_abs_epi8(raw), thirty_nine);
        let base = _mm_shuffle_epi8(table, _mm_min_epu8(magnitude, fifteen));
        let high = _mm_add_epi8(
            _mm_cmpgt_epi8(magnitude, fifteen),
            _mm_cmpgt_epi8(magnitude, thirty_eight),
        );
        let costs = _mm_sub_epi8(base, high);
        sum = _mm_add_epi32(sum, _mm_sad_epu8(costs, zero));
    }
    let vector_cost = _mm_cvtsi128_si32(_mm_add_epi32(sum, _mm_srli_si128::<8>(sum))) as usize;
    vector_cost
        + tail
            .iter()
            .map(|&byte| usize::from(super::RLE_NONZERO_BITS[usize::from(byte)]))
            .sum::<usize>()
}
