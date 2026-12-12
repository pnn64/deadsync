//! Four consecutive ChaCha12 blocks. A fresh key starts at counter and nonce zero.
const SIGMA: [u32; 4] = [0x61707865, 0x3320646e, 0x79622d32, 0x6b206574];

pub(super) fn generate(key: &[u32; 8], block: u32, out: &mut [u32; 64]) {
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU and OS support the instructions used by this function.
        return unsafe { avx2(key, block, out) };
    }
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    if std::is_x86_feature_detected!("sse2") {
        // SAFETY: SSE2 is available on this CPU.
        return unsafe { sse2(key, block, out) };
    }
    portable(key, block, out)
}

pub(super) fn portable(key: &[u32; 8], block: u32, out: &mut [u32; 64]) {
    // One row per 128-bit vector. Interleave two blocks to hide the latency
    // of the dependent rotates without spilling the state on 16-register CPUs.
    let lo = key[..4].try_into().unwrap();
    let hi = key[4..].try_into().unwrap();
    for (i, dst) in out.as_chunks_mut::<32>().0.iter_mut().enumerate() {
        let n = block + 2 * i as u32;
        let initial = [
            [SIGMA, lo, hi, [n, 0, 0, 0]],
            [SIGMA, lo, hi, [n + 1, 0, 0, 0]],
        ];
        let mut blocks = initial;
        for _ in 0..6 {
            for [a, b, c, d] in &mut blocks {
                quarter(a, b, c, d);
                b.rotate_left(1);
                c.rotate_left(2);
                d.rotate_right(1);
                quarter(a, b, c, d);
                b.rotate_right(1);
                c.rotate_right(2);
                d.rotate_left(1);
            }
        }
        for j in 0..2 {
            for r in 0..4 {
                for lane in 0..4 {
                    dst[j * 16 + r * 4 + lane] =
                        blocks[j][r][lane].wrapping_add(initial[j][r][lane]);
                }
            }
        }
    }
}

#[inline(always)]
fn quarter(a: &mut [u32; 4], b: &mut [u32; 4], c: &mut [u32; 4], d: &mut [u32; 4]) {
    for i in 0..4 {
        a[i] = a[i].wrapping_add(b[i]);
        d[i] = (d[i] ^ a[i]).rotate_left(16);
        c[i] = c[i].wrapping_add(d[i]);
        b[i] = (b[i] ^ c[i]).rotate_left(12);
        a[i] = a[i].wrapping_add(b[i]);
        d[i] = (d[i] ^ a[i]).rotate_left(8);
        c[i] = c[i].wrapping_add(d[i]);
        b[i] = (b[i] ^ c[i]).rotate_left(7);
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
macro_rules! rounds {
    ($state:ident,$add:ident,$xor:ident,$or:ident,$left:ident,$right:ident,$permute:ident,$rot16:ident,$rot8:ident) => {{
        macro_rules! quarter {
            ($a:ident,$b:ident,$c:ident,$d:ident) => {{
                $a = $add($a, $b);
                $d = $rot16($xor($a, $d));
                $c = $add($c, $d);
                let t = $xor($b, $c);
                $b = $or($left::<12>(t), $right::<20>(t));
                $a = $add($a, $b);
                $d = $rot8($xor($a, $d));
                $c = $add($c, $d);
                let t = $xor($b, $c);
                $b = $or($left::<7>(t), $right::<25>(t));
            }};
        }
        for _ in 0..6 {
            for rows in &mut $state {
                let [mut a, mut b, mut c, mut d] = *rows;
                quarter!(a, b, c, d);
                // Align diagonals on b, the last result of each round.
                // This lets the three shuffles overlap the final rotation.
                a = $permute::<0x93>(a);
                c = $permute::<0x39>(c);
                d = $permute::<0x4e>(d);
                quarter!(a, b, c, d);
                *rows = [
                    $permute::<0x39>(a),
                    b,
                    $permute::<0x93>(c),
                    $permute::<0x4e>(d),
                ];
            }
        }
    }};
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
pub(super) unsafe fn sse2(key: &[u32; 8], block: u32, out: &mut [u32; 64]) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;
    // SAFETY: all three loads read four initialized words without requiring alignment.
    let (a, b, c) = unsafe {
        (
            _mm_loadu_si128(SIGMA.as_ptr().cast()),
            _mm_loadu_si128(key.as_ptr().cast()),
            _mm_loadu_si128(key[4..].as_ptr().cast()),
        )
    };
    let initial: [[__m128i; 4]; 4] =
        std::array::from_fn(|i| [a, b, c, _mm_cvtsi32_si128(block as i32 + i as i32)]);
    let mut blocks = initial;
    let rotate16 = |v| _mm_shufflehi_epi16::<0xb1>(_mm_shufflelo_epi16::<0xb1>(v));
    let rotate8 = |v| _mm_or_si128(_mm_slli_epi32::<8>(v), _mm_srli_epi32::<24>(v));
    rounds!(
        blocks,
        _mm_add_epi32,
        _mm_xor_si128,
        _mm_or_si128,
        _mm_slli_epi32,
        _mm_srli_epi32,
        _mm_shuffle_epi32,
        rotate16,
        rotate8
    );
    for i in 0..4 {
        for j in 0..4 {
            let v = _mm_add_epi32(blocks[i][j], initial[i][j]);
            // SAFETY: each row occupies four words within the 64-word buffer.
            unsafe {
                _mm_storeu_si128(out[16 * i + 4 * j..].as_mut_ptr().cast(), v);
            }
        }
    }
}

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
#[target_feature(enable = "avx2")]
unsafe fn avx2(key: &[u32; 8], block: u32, out: &mut [u32; 64]) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    // Each 128-bit half holds one row of one block. Run two pairs in parallel.
    let count = block as i32;
    let (a, b, c) = unsafe {
        // SAFETY: each load reads four initialized u32s, with no alignment requirement.
        (
            _mm256_broadcastsi128_si256(_mm_loadu_si128(SIGMA.as_ptr().cast())),
            _mm256_broadcastsi128_si256(_mm_loadu_si128(key.as_ptr().cast())),
            _mm256_broadcastsi128_si256(_mm_loadu_si128(key[4..].as_ptr().cast())),
        )
    };
    let initial = [
        [
            a,
            b,
            c,
            _mm256_setr_epi32(count, 0, 0, 0, count + 1, 0, 0, 0),
        ],
        [
            a,
            b,
            c,
            _mm256_setr_epi32(count + 2, 0, 0, 0, count + 3, 0, 0, 0),
        ],
    ];
    let mut pairs = initial;
    let rol16 = _mm256_broadcastsi128_si256(_mm_setr_epi8(
        2, 3, 0, 1, 6, 7, 4, 5, 10, 11, 8, 9, 14, 15, 12, 13,
    ));
    let rol8 = _mm256_broadcastsi128_si256(_mm_setr_epi8(
        3, 0, 1, 2, 7, 4, 5, 6, 11, 8, 9, 10, 15, 12, 13, 14,
    ));
    let rotate16 = |v| _mm256_shuffle_epi8(v, rol16);
    let rotate8 = |v| _mm256_shuffle_epi8(v, rol8);
    rounds!(
        pairs,
        _mm256_add_epi32,
        _mm256_xor_si256,
        _mm256_or_si256,
        _mm256_slli_epi32,
        _mm256_srli_epi32,
        _mm256_shuffle_epi32,
        rotate16,
        rotate8
    );
    for i in 0..2 {
        let [a, b, c, d] = std::array::from_fn(|r| _mm256_add_epi32(pairs[i][r], initial[i][r]));
        let rows = [
            _mm256_permute2x128_si256::<0x20>(a, b),
            _mm256_permute2x128_si256::<0x20>(c, d),
            _mm256_permute2x128_si256::<0x31>(a, b),
            _mm256_permute2x128_si256::<0x31>(c, d),
        ];
        for (dst, row) in out[i * 32..].as_chunks_mut::<8>().0.iter_mut().zip(rows) {
            // SAFETY: each chunk provides eight writable u32s. Stores can be unaligned.
            unsafe {
                _mm256_storeu_si256(dst.as_mut_ptr().cast(), row);
            }
        }
    }
}
