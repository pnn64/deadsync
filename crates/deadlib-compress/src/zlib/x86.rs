#[cfg(any(not(target_feature = "bmi2"), test))]
use super::inflate::{Inflater, WideTables};
use super::{
    Bits, DIST_BASE, DIST_EXTRA, Entry, Error, FIXED_CODES, FIXED_DISTANCE_CODES,
    FIXED_LENGTH_TOKENS, Huffman, LENGTH_BASE, LENGTH_EXTRA, Output, Writer, matcher,
};
use core::arch::x86_64::{
    __m128i, _mm_abs_epi8, _mm_add_epi8, _mm_add_epi32, _mm_cmpgt_epi8, _mm_cvtsi128_si32,
    _mm_loadl_epi64, _mm_loadu_si128, _mm_min_epu8, _mm_sad_epu8, _mm_set1_epi8, _mm_set1_epi16,
    _mm_set1_epi32, _mm_setr_epi8, _mm_setzero_si128, _mm_shuffle_epi8,
    _mm_srli_si128, _mm_storeu_si128, _mm_sub_epi8, _mm256_cmpeq_epi8, _mm256_loadu_si256,
    _mm256_movemask_epi8, _mm256_set1_epi8, _mm256_storeu_si256,
};

pub(super) fn rle_block(
    writer: &mut Writer,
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
    writer: &mut Writer,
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
    if std::is_x86_feature_detected!("avx2")
        && std::is_x86_feature_detected!("bmi2")
        && std::is_x86_feature_detected!("ssse3")
    {
        // SAFETY: AVX2, BMI2, and SSSE3 availability are checked above.
        unsafe { inflate_avx2_bmi2(bits, output, written, fixed, window, limit) }
    } else if std::is_x86_feature_detected!("bmi2") {
        // SAFETY: BMI2 availability is checked above.
        unsafe { bmi2(bits, output, written, fixed, window, limit) }
    } else {
        super::inflate_sized_codes::<O, true, false>(bits, output, written, fixed, window, limit)
    }
}

#[target_feature(enable = "avx2,bmi2,ssse3")]
unsafe fn inflate_avx2_bmi2<O: Output>(
    bits: &mut Bits<'_>,
    output: O,
    written: &mut usize,
    fixed: bool,
    window: usize,
    limit: usize,
) -> Result<(), Error> {
    super::inflate_sized_codes::<O, true, true>(bits, output, written, fixed, window, limit)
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
    super::inflate_sized_codes::<O, true, false>(bits, output, written, fixed, window, limit)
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
    if std::is_x86_feature_detected!("avx2")
        && std::is_x86_feature_detected!("bmi2")
        && std::is_x86_feature_detected!("ssse3")
    {
        // SAFETY: AVX2, BMI2, and SSSE3 availability are checked above.
        unsafe { wide_codes_avx2_bmi2(inflater, bits, output, written, tables) }
    } else if std::is_x86_feature_detected!("bmi2") {
        // SAFETY: BMI2 availability is checked above.
        unsafe { wide_codes_bmi2(inflater, bits, output, written, tables) }
    } else {
        inflater.decode_wide_codes::<false>(bits, output, written, tables)
    }
}

#[cfg(not(target_feature = "bmi2"))]
#[target_feature(enable = "avx2,bmi2,ssse3")]
unsafe fn wide_codes_avx2_bmi2(
    inflater: &mut Inflater,
    bits: &mut Bits<'_>,
    output: &mut [u8],
    written: &mut usize,
    tables: &mut Vec<WideTables>,
) -> Result<bool, Error> {
    inflater.decode_wide_codes::<true>(bits, output, written, tables)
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
    inflater.decode_wide_codes::<false>(bits, output, written, tables)
}

/// Shuffle masks replicating `d` source bytes into a 16-byte vector for `d in 3, 5, 6, 7`.
/// Each mask repeats an exact multiple of `d` bytes in its first `SHUF_STEP[d]` bytes,
/// so storing 16 bytes and advancing by `SHUF_STEP[d]` keeps phase 0 without reloading.
const SHUF_MASKS: [[u8; 16]; 8] = [
    [0; 16],
    [0; 16],
    [0; 16],
    [0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2, 0], // d=3, step=15
    [0; 16],
    [0, 1, 2, 3, 4, 0, 1, 2, 3, 4, 0, 1, 2, 3, 4, 0], // d=5, step=15
    [0, 1, 2, 3, 4, 5, 0, 1, 2, 3, 4, 5, 0, 1, 2, 3], // d=6, step=12
    [0, 1, 2, 3, 4, 5, 6, 0, 1, 2, 3, 4, 5, 6, 0, 1], // d=7, step=14
];
const SHUF_STEP: [usize; 8] = [0, 16, 16, 15, 16, 15, 12, 14];

/// Wild-copy `len` bytes from `dst - distance` to `dst` using SSSE3/AVX2.
///
/// # Safety
/// - `distance >= 1` and `dst.sub(distance)` is valid inside the output buffer.
/// - `dst` has at least `len + 32` writable bytes remaining in the output buffer.
/// - AVX2 and SSSE3 are available on the current CPU.
#[inline]
#[target_feature(enable = "avx2,ssse3")]
unsafe fn copy_match_wild_avx2(dst: *mut u8, distance: usize, len: usize) {
    // SAFETY: Caller guarantees `dst - distance` is valid and `dst` has `len + 32` writable bytes.
    unsafe {
        let mut src = dst.sub(distance);
        let end = dst.add(len);
        if distance >= 16 {
            let first = _mm_loadu_si128(src.cast());
            _mm_storeu_si128(dst.cast(), first);
            if len <= 16 {
                return;
            }
            let mut d = dst.add(16);
            src = src.add(16);
            if distance >= 32 {
                while d < end {
                    let v = _mm256_loadu_si256(src.cast());
                    _mm256_storeu_si256(d.cast(), v);
                    src = src.add(32);
                    d = d.add(32);
                }
            } else {
                while d < end {
                    let v = _mm_loadu_si128(src.cast());
                    _mm_storeu_si128(d.cast(), v);
                    src = src.add(16);
                    d = d.add(16);
                }
            }
            return;
        }
        if distance >= 8 {
            let mut d = dst;
            // `src + 8 <= d` holds at every step because `distance >= 8`.
            let w0 = src.cast::<u64>().read_unaligned();
            d.cast::<u64>().write_unaligned(w0);
            if len <= 8 {
                return;
            }
            let w1 = src.add(8).cast::<u64>().read_unaligned();
            d.add(8).cast::<u64>().write_unaligned(w1);
            if len <= 16 {
                return;
            }
            src = src.add(16);
            d = d.add(16);
            while d < end {
                let a = src.cast::<u64>().read_unaligned();
                d.cast::<u64>().write_unaligned(a);
                let b = src.add(8).cast::<u64>().read_unaligned();
                d.add(8).cast::<u64>().write_unaligned(b);
                src = src.add(16);
                d = d.add(16);
            }
            return;
        }
        if distance == 1 {
            let b = *src as i8;
            if len <= 16 {
                _mm_storeu_si128(dst.cast(), _mm_set1_epi8(b));
                return;
            }
            let v = _mm256_set1_epi8(b);
            let mut d = dst;
            while d < end {
                _mm256_storeu_si256(d.cast(), v);
                d = d.add(32);
            }
            return;
        }
        let (v, step) = match distance {
            2 => (_mm_set1_epi16(src.cast::<i16>().read_unaligned()), 16usize),
            4 => (_mm_set1_epi32(src.cast::<i32>().read_unaligned()), 16usize),
            _ => {
                // `d` is 3, 5, 6, or 7. `src` is at least `d` bytes before `dst` and
                // `dst` has >= 32 bytes after it, so an 8-byte load at `src` is always in bounds.
                let raw = _mm_loadl_epi64(src.cast());
                let mask = _mm_loadu_si128(SHUF_MASKS.get_unchecked(distance).as_ptr().cast());
                (_mm_shuffle_epi8(raw, mask), *SHUF_STEP.get_unchecked(distance))
            }
        };
        let mut d = dst;
        _mm_storeu_si128(d.cast(), v);
        d = d.add(step);
        while d < end {
            _mm_storeu_si128(d.cast(), v);
            d = d.add(step);
        }
    }
}

/// Cold exact-length copy near the end of a partial output buffer where a
/// 32-byte wild-copy overrun would exceed `output_len`. Outlined so `memset`/
/// `memcpy` calls never clobber registers in the hot `inflate_fast_avx2` loop.
#[cold]
#[inline(never)]
unsafe fn copy_match_exact(mut dst: *mut u8, distance: usize, len: usize) {
    // SAFETY: Caller guarantees `dst - distance` is valid and `dst` has `len` writable bytes.
    unsafe {
        let src_start = dst.sub(distance);
        if distance == 1 {
            core::ptr::write_bytes(dst, *src_start, len);
        } else {
            let mut left = len;
            let mut avail = distance;
            while left != 0 {
                let chunk = avail.min(left);
                core::ptr::copy_nonoverlapping(src_start, dst, chunk);
                dst = dst.add(chunk);
                avail += chunk;
                left -= chunk;
            }
        }
    }
}

/// Bounds-check-free x86-64 AVX2+BMI2+SSSE3 inflate inner loop.
///
/// Kept out-of-line so the hot token loop owns the full GPR file without
/// competing with outer `WideTables` / dynamic-header setup registers.
#[inline(never)]
#[target_feature(enable = "avx2,bmi2,ssse3")]
pub(super) unsafe fn inflate_fast_avx2<E: Entry, const PARTIAL_OUTPUT: bool>(
    bits: &mut Bits<'_>,
    output: &mut [u8],
    pos: &mut usize,
    dist: &Huffman<32>,
    fast: &[E; 4096],
    distance_fast: &[u32; 512],
    window: usize,
) -> Result<bool, Error> {
    // 258-byte max match + 32-byte AVX2 wild-copy overrun slack for full-buffer decode;
    // partial output checks `produced + len + 32 <= output_len` before wild-copying and
    // only needs 16 bytes for unrolled literal pairs (<=6B) and fused short matches (8B).
    let headroom = if PARTIAL_OUTPUT { 16 } else { 290 };
    if bits.input.len() < 8 || output.len() < headroom {
        return Ok(false);
    }
    let input_ptr = bits.input.as_ptr();
    let input_end = bits.input.len() - 8;
    let output_end = output.len() - headroom;
    let out_ptr = output.as_mut_ptr();
    let fast_ptr = fast.as_ptr();
    let dist_ptr = distance_fast.as_ptr();

    let mut cursor = bits.pos;
    let mut word = bits.word;
    let mut count = bits.count;
    let mut produced = *pos;
    let mut ended = false;
    if cursor > input_end || produced > output_end {
        return Ok(false);
    }

    // SAFETY: All pointer accesses below are bounded by `cursor <= input_end`
    // (8 readable input bytes), `produced <= output_end` (`headroom` writable
    // output bytes), `fast_ptr` (4096 entries indexed by `& 4095`), `dist_ptr`
    // (512 entries indexed by `& 511`), and explicit checks on `distance` / `len`.
    unsafe {
        debug_assert!(count < 64);
        let bytes = input_ptr.add(cursor).cast::<u64>().read_unaligned().to_le();
        word |= bytes << count;
        cursor += usize::from((63 - count) / 8);
        count |= 56;
        let mut entry = *fast_ptr.add((word & 4095) as usize);

        'decode: loop {
            let next = 'token: {
                let n = entry.bits();
                if n == 0 {
                    break 'decode;
                }
                if entry.literal() {
                    let (val, lit_count) = entry.literal_u16();
                    out_ptr
                        .add(produced)
                        .cast::<u16>()
                        .write_unaligned(val.to_le());
                    produced += lit_count;
                    word >>= n;
                    count -= n;

                    let e2 = *fast_ptr.add((word & 4095) as usize);
                    if !E::PAIRED {
                        // Single-byte primary table (`u16`): unroll up to 3 literals
                        // per 64-bit refill and reuse `e2`/`e3` directly as `next`
                        // when non-literal (zero duplicate table lookups).
                        let n2 = e2.bits();
                        if n2 != 0 && e2.literal() {
                            let (val2, lit_count2) = e2.literal_u16();
                            out_ptr
                                .add(produced)
                                .cast::<u16>()
                                .write_unaligned(val2.to_le());
                            produced += lit_count2;
                            word >>= n2;
                            count -= n2;

                            let e3 = *fast_ptr.add((word & 4095) as usize);
                            let n3 = e3.bits();
                            if n3 != 0 && e3.literal() {
                                let (val3, lit_count3) = e3.literal_u16();
                                out_ptr
                                    .add(produced)
                                    .cast::<u16>()
                                    .write_unaligned(val3.to_le());
                                produced += lit_count3;
                                word >>= n3;
                                count -= n3;
                                break 'token *fast_ptr.add((word & 4095) as usize);
                            }
                            break 'token e3;
                        }
                    }
                    break 'token e2;
                }

                let token_word = word;
                let token_count = count;
                word >>= n;
                count -= n;

                let combined = entry.short_match();
                if combined != 0 {
                    let len = ((combined >> 4) & 7) as usize + 3;
                    let extra_bits = ((combined >> 7) & 15) as u8;
                    let base = ((combined >> 11) & 0x7fff) as usize;
                    let distance = base + (word & ((1u64 << extra_bits) - 1)) as usize;
                    if distance > produced || distance > window {
                        return Err(Error::Invalid("distance outside history window"));
                    }
                    word >>= extra_bits;
                    count -= extra_bits;
                    let src = out_ptr.add(produced - distance);
                    let w = src.cast::<u64>().read_unaligned();
                    out_ptr.add(produced).cast::<u64>().write_unaligned(w);
                    produced += len;
                    break 'token *fast_ptr.add((word & 4095) as usize);
                }

                let symbol = entry.symbol();
                let index = symbol.wrapping_sub(257);
                if index > 28 {
                    if symbol == 256 {
                        ended = true;
                        break 'decode;
                    }
                    return Err(Error::Invalid("reserved literal symbol"));
                }
                let len = match index {
                    0..=7 => index + 3,
                    28 => 258,
                    _ => {
                        let extra_n = *LENGTH_EXTRA.get_unchecked(index);
                        let extra = (word & ((1u64 << extra_n) - 1)) as usize;
                        word >>= extra_n;
                        count -= extra_n;
                        *LENGTH_BASE.get_unchecked(index) + extra
                    }
                };
                if PARTIAL_OUTPUT && produced + len > output_end + 16 {
                    word = token_word;
                    count = token_count;
                    break 'decode;
                }
                let dist_entry = *dist_ptr.add((word & 511) as usize);
                let total = (dist_entry & 31) as u8;
                let distance = if total != 0 {
                    let base = (dist_entry >> 9) as usize;
                    if base == 0 {
                        return Err(Error::Invalid("reserved distance symbol"));
                    }
                    let code_bits = (dist_entry >> 5) & 15;
                    let extra = (word & ((1u64 << total) - 1)) >> code_bits;
                    word >>= total;
                    count -= total;
                    base + extra as usize
                } else {
                    bits.word = word;
                    bits.count = count;
                    bits.pos = cursor;
                    let sym = dist.decode_slow(bits)?;
                    word = bits.word;
                    count = bits.count;
                    if sym >= 30 {
                        return Err(Error::Invalid("reserved distance symbol"));
                    }
                    let extra_n = *DIST_EXTRA.get_unchecked(sym);
                    let d = *DIST_BASE.get_unchecked(sym) + (word & ((1u64 << extra_n) - 1)) as usize;
                    word >>= extra_n;
                    count -= extra_n;
                    d
                };
                if distance > produced || distance > window {
                    return Err(Error::Invalid("distance outside history window"));
                }
                // For PARTIAL_OUTPUT (`headroom == 16`), `produced + len + 16 <= output_end`
                // is equivalent to `produced + len + 32 <= output_len` without keeping
                // `output_len` live in a register across the token loop.
                if !PARTIAL_OUTPUT || produced + len + 16 <= output_end {
                    copy_match_wild_avx2(out_ptr.add(produced), distance, len);
                } else {
                    copy_match_exact(out_ptr.add(produced), distance, len);
                }
                produced += len;
                *fast_ptr.add((word & 4095) as usize)
            };

            if cursor > input_end || produced > output_end {
                break 'decode;
            }
            debug_assert!(count < 64);
            let bytes = input_ptr.add(cursor).cast::<u64>().read_unaligned().to_le();
            word |= bytes << count;
            cursor += usize::from((63 - count) / 8);
            count |= 56;
            entry = next;
        }
    }
    bits.pos = cursor;
    bits.word = word;
    bits.count = count;
    *pos = produced;
    Ok(ended)
}

const fn pack_dist_entry(distance: usize) -> u32 {
    let value = distance - 1;
    let index = if value < 4 {
        value
    } else {
        let high = value.ilog2() as usize;
        high * 2 + ((value >> (high - 1)) & 1)
    };
    (FIXED_DISTANCE_CODES[index].0 as u32)
        | ((DIST_EXTRA[index] as u32) << 5)
        | ((DIST_BASE[index] as u32) << 9)
}

/// Packed `(fixed_code[0..5] | extra_bits[5..9] | dist_base[9..24])` for `distance - 1` in `0..256`.
const DIST_LUT_SHORT: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut v = 0;
    while v < 256 {
        table[v] = pack_dist_entry(v + 1);
        v += 1;
    }
    table
};

/// Packed distance metadata for `distance - 1` in `256..=32767`, indexed by `(distance - 1) >> 7`.
const DIST_LUT_LONG: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut bucket = 2;
    while bucket < 256 {
        table[bucket] = pack_dist_entry((bucket << 7) + 1);
        bucket += 1;
    }
    table
};

#[inline]
#[target_feature(enable = "avx2,bmi1")]
unsafe fn prefix_avx2(a: *const u8, b: *const u8, len: usize) -> usize {
    // SAFETY: Caller guarantees `a` and `b` each have `len` readable bytes.
    unsafe {
        let mut equal = 0usize;
        // Fast check for the first 8 bytes (handles the common short-match case in 3 instructions).
        if len >= 8 {
            let diff = a.cast::<u64>().read_unaligned() ^ b.cast::<u64>().read_unaligned();
            if diff != 0 {
                return (diff.trailing_zeros() >> 3) as usize;
            }
            equal = 8;
        }
        while equal + 32 <= len {
            let va = _mm256_loadu_si256(a.add(equal).cast());
            let vb = _mm256_loadu_si256(b.add(equal).cast());
            let mask = _mm256_movemask_epi8(_mm256_cmpeq_epi8(va, vb)) as u32;
            if mask != u32::MAX {
                return equal + (!mask).trailing_zeros() as usize;
            }
            equal += 32;
        }
        while equal + 8 <= len {
            let diff =
                a.add(equal).cast::<u64>().read_unaligned() ^ b.add(equal).cast::<u64>().read_unaligned();
            if diff != 0 {
                return equal + (diff.trailing_zeros() >> 3) as usize;
            }
            equal += 8;
        }
        while equal < len && *a.add(equal) == *b.add(equal) {
            equal += 1;
        }
        equal
    }
}

#[inline]
pub(super) fn fast_block(
    w: &mut Writer,
    matcher: &mut matcher::Matcher,
    data: &[u8],
    base: usize,
    start: usize,
    end: usize,
    final_block: bool,
) -> bool {
    if !std::is_x86_feature_detected!("avx2")
        || !std::is_x86_feature_detected!("bmi2")
        || !std::is_x86_feature_detected!("bmi1")
    {
        return false;
    }
    // SAFETY: AVX2, BMI2, and BMI1 are checked above.
    unsafe { fast_block_avx2(w, matcher, data, base, start, end, final_block) };
    true
}

#[inline(never)]
#[target_feature(enable = "avx2,bmi2,bmi1")]
unsafe fn insert_match_outlined(
    matcher: &mut matcher::Matcher,
    data: &[u8],
    base: usize,
    pos: usize,
    len: usize,
    distance: usize,
) {
    matcher.insert_match(data, base, pos, len, distance);
}

#[target_feature(enable = "avx2,bmi2,bmi1")]
unsafe fn fast_block_avx2(
    w: &mut Writer,
    matcher: &mut matcher::Matcher,
    data: &[u8],
    base: usize,
    start: usize,
    end: usize,
    final_block: bool,
) {
    let checkpoint = w.start_fixed(final_block);
    let block_len = end - start;
    // Worst-case fixed Huffman emission: 9 bits/byte + 7-bit EOB + 16-byte flush margin.
    let needed = (block_len * 9).div_ceil(8) + 32;
    if w.bytes.capacity() - w.bytes.len() < needed {
        w.bytes.reserve(needed);
    }

    let data_ptr = data.as_ptr();
    let data_len = data.len();
    let out_ptr = w.bytes.as_mut_ptr();
    let mut out_pos = w.bytes.len();
    let mut word = w.word;
    let mut count = w.count;
    let checkpoint_bit_origin = checkpoint.bytes * 8 + usize::from(checkpoint.count);
    let chained = matcher.chained();

    macro_rules! emit {
        ($val:expr, $bits:expr) => {{
            // Invariant: `count < 32` and `$bits <= 32`, so `count + $bits <= 63`.
            word |= u64::from($val) << count;
            count += $bits;
            if count >= 32 {
                // SAFETY: Caller is inside `unsafe` and `needed` guarantees spare capacity.
                out_ptr
                    .add(out_pos)
                    .cast::<u32>()
                    .write_unaligned((word as u32).to_le());
                out_pos += 4;
                word >>= 32;
                count -= 32;
            }
        }};
    }

    let mut pos = start;
    let mut misses = 0usize;
    // SAFETY: Every pointer read into `data` is guarded by `pos + 3 < data_len`,
    // `dist <= pos` & `dist <= WINDOW`, and `max_len <= end - pos <= data_len - pos`.
    unsafe {
        while pos < end {
            let mut best_len = 2usize;
            let mut distance = 0usize;
            if pos + 3 < data_len {
                let cur_ptr = data_ptr.add(pos);
                let cur_word = cur_ptr.cast::<u32>().read_unaligned().to_le();
                let cur_abs = base + pos;
                let candidate = matcher.insert_word(cur_word, cur_abs);
                let max_len = (end - pos).min(258);
                if let Some(cand_abs) = candidate
                    && max_len >= 3
                {
                    let cur_3 = cur_word & 0x00ff_ffff;
                    let mut dist = cur_abs - cand_abs;
                    let searches = if chained {
                        let bits = out_pos * 8 + usize::from(count) - checkpoint_bit_origin;
                        matcher::searches(bits, pos - start)
                    } else {
                        1
                    };
                    if searches == 1 {
                        let prev_ptr = cur_ptr.sub(dist);
                        if (prev_ptr.cast::<u32>().read_unaligned().to_le() & 0x00ff_ffff) == cur_3
                        {
                            best_len = prefix_avx2(prev_ptr, cur_ptr, max_len);
                            distance = dist;
                        }
                    } else {
                        let prev_ring = matcher.previous_ring().unwrap_unchecked();
                        let mut end_byte = *cur_ptr.add(2);
                        let mut left = searches;
                        loop {
                            let prev_ptr = cur_ptr.sub(dist);
                            if *prev_ptr.add(best_len) == end_byte
                                && (prev_ptr.cast::<u32>().read_unaligned().to_le() & 0x00ff_ffff)
                                    == cur_3
                            {
                                let matched = prefix_avx2(prev_ptr, cur_ptr, max_len);
                                if matched > best_len {
                                    best_len = matched;
                                    distance = dist;
                                    if best_len == max_len {
                                        break;
                                    }
                                    end_byte = *cur_ptr.add(best_len);
                                }
                            }
                            left -= 1;
                            if left == 0 {
                                break;
                            }
                            let step = *prev_ring.get_unchecked((cur_abs - dist) & 32767) as usize;
                            if step == 0 {
                                break;
                            }
                            dist += step;
                            if dist > matcher::WINDOW || dist > pos {
                                break;
                            }
                        }
                    }
                }
            }
            if best_len >= 3 {
                misses = 0;
                // The whole token is at most 8 + 5 + 5 + 13 = 31 bits.
                let (code, n) = *FIXED_LENGTH_TOKENS.get_unchecked(best_len - 3);
                let dist_val = distance - 1;
                let dist_info = if dist_val < 256 {
                    *DIST_LUT_SHORT.get_unchecked(dist_val)
                } else {
                    *DIST_LUT_LONG.get_unchecked(dist_val >> 7)
                };
                let dist_code = dist_info & 31;
                let dist_extra = ((dist_info >> 5) & 15) as u8;
                let dist_base = (dist_info >> 9) as usize;
                let token = u32::from(code)
                    | (dist_code << n)
                    | (((distance - dist_base) as u32) << (n + 5));
                emit!(token, n + 5 + dist_extra);
                if chained {
                    insert_match_outlined(matcher, data, base, pos, best_len, distance);
                }
                pos += best_len;
            } else {
                let lit_count = (1 + (misses >> 8)).min(16).min(end - pos);
                if lit_count == 1 {
                    let (code, n) = *FIXED_CODES.get_unchecked(usize::from(*data_ptr.add(pos)));
                    emit!(u32::from(code), n);
                } else {
                    let mut p = pos;
                    let lit_end = pos + lit_count;
                    // Pack 3 fixed literals (at most 27 bits) into a single emit!
                    while p + 3 <= lit_end {
                        let (c0, n0) = *FIXED_CODES.get_unchecked(usize::from(*data_ptr.add(p)));
                        let (c1, n1) =
                            *FIXED_CODES.get_unchecked(usize::from(*data_ptr.add(p + 1)));
                        let (c2, n2) =
                            *FIXED_CODES.get_unchecked(usize::from(*data_ptr.add(p + 2)));
                        let n01 = n0 + n1;
                        let packed = u32::from(c0) | (u32::from(c1) << n0) | (u32::from(c2) << n01);
                        emit!(packed, n01 + n2);
                        p += 3;
                    }
                    while p < lit_end {
                        let (c, n) = *FIXED_CODES.get_unchecked(usize::from(*data_ptr.add(p)));
                        emit!(u32::from(c), n);
                        p += 1;
                    }
                }
                misses += lit_count;
                pos += lit_count;
            }
        }
        // Flush any remaining complete bytes back into Writer (keeping `w.count < 8`).
        let complete = usize::from(count / 8);
        if complete != 0 {
            out_ptr
                .add(out_pos)
                .cast::<u32>()
                .write_unaligned((word as u32).to_le());
            out_pos += complete;
            word >>= complete * 8;
            count &= 7;
        }
        w.bytes.set_len(out_pos);
        w.word = word;
        w.count = count;
    }
    w.finish_fixed(checkpoint, &data[start..end], final_block);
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

#[cfg(test)]
#[test]
fn avx2_copy_match_and_distance_lut_are_exact() {
    for distance in 1..=32768usize {
        let index = super::distance_code(distance);
        let dist_val = distance - 1;
        let info = if dist_val < 256 {
            DIST_LUT_SHORT[dist_val]
        } else {
            DIST_LUT_LONG[dist_val >> 7]
        };
        assert_eq!(info & 31, u32::from(FIXED_DISTANCE_CODES[index].0));
        assert_eq!((info >> 5) & 15, u32::from(DIST_EXTRA[index]));
        assert_eq!((info >> 9) as usize, DIST_BASE[index]);
    }
    if !std::is_x86_feature_detected!("avx2") || !std::is_x86_feature_detected!("ssse3") {
        return;
    }
    for distance in 1..=64usize {
        for len in [3usize, 4, 5, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 100, 258] {
            let mut actual = vec![0u8; 96 + len + 64];
            for (i, b) in actual[..96].iter_mut().enumerate() {
                *b = ((i * 37 + 11) ^ (i >> 2)) as u8;
            }
            let mut expected = actual.clone();
            for i in 0..len {
                expected[96 + i] = expected[96 + i - distance];
            }
            // SAFETY: AVX2 and SSSE3 confirmed above; 64 bytes trailing slack > 32.
            unsafe {
                copy_match_wild_avx2(actual.as_mut_ptr().add(96), distance, len);
            }
            assert_eq!(
                &actual[96..96 + len],
                &expected[96..96 + len],
                "distance={distance} len={len}"
            );
        }
    }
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
