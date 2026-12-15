//! Eight-counter bitsliced AES for SSE2 machines missing AES or CLMUL.
//! FIPS 197 sections 5.1 and 5.2. No secret-dependent table addresses.
use super::{Key, V, load, store};
#[cfg(target_arch = "x86")]
use core::arch::x86::*;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::*;
use core::ops::{BitAnd, BitXor};

mod ghash;
use super::super::sbox;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
struct Plane(V);
impl BitXor for Plane {
    type Output = Self;
    #[inline(always)]
    fn bitxor(self, r: Self) -> Self {
        // SAFETY: SSE2 is enabled on these targets.
        Self(unsafe { _mm_xor_si128(self.0, r.0) })
    }
}
impl BitAnd for Plane {
    type Output = Self;
    #[inline(always)]
    fn bitand(self, r: Self) -> Self {
        // SAFETY: SSE2 is enabled on these targets.
        Self(unsafe { _mm_and_si128(self.0, r.0) })
    }
}

// One bit in each byte of a plane belongs to each of eight counters.
// Transpose the eight independent 8x8 bit matrices in each 64-bit lane.
// The same operation restores the original byte layout.
#[inline(always)]
fn transpose(mut v: [V; 8]) -> [V; 8] {
    macro_rules! swap {
        ($step:literal,$mask:expr) => {
            for i in 0..8 {
                if i & $step == 0 {
                    let j = i + $step;
                    let t = _mm_and_si128(
                        _mm_xor_si128(_mm_srli_epi64::<$step>(v[i]), v[j]),
                        _mm_set1_epi8($mask),
                    );
                    v[j] = _mm_xor_si128(v[j], t);
                    v[i] = _mm_xor_si128(v[i], _mm_slli_epi64::<$step>(t));
                }
            }
        };
    }
    // SAFETY: all operations use baseline SSE2.
    unsafe {
        swap!(1, 0x55);
        swap!(2, 0x33);
        swap!(4, 0x0f);
    }
    v
}

#[inline(always)]
unsafe fn shift<const SHUFFLE: bool>(v: V) -> V {
    // SAFETY: only the SSSE3 entry point selects byte shuffles.
    unsafe {
        if SHUFFLE {
            _mm_shuffle_epi8(
                v,
                _mm_setr_epi8(0, 5, 10, 15, 4, 9, 14, 3, 8, 13, 2, 7, 12, 1, 6, 11),
            )
        } else {
            // Rotate the odd rows by one column, then the lower two
            // rows by two columns. Each dword holds one AES column.
            let odd = _mm_set1_epi32(0xff00ff00u32 as i32);
            let half = _mm_set1_epi32(0xffff0000u32 as i32);
            let t = _mm_or_si128(
                _mm_andnot_si128(odd, v),
                _mm_and_si128(odd, _mm_shuffle_epi32::<0x39>(v)),
            );
            _mm_or_si128(
                _mm_andnot_si128(half, t),
                _mm_and_si128(half, _mm_shuffle_epi32::<0x4e>(t)),
            )
        }
    }
}

#[inline(always)]
unsafe fn mix<const SHUFFLE: bool>(v: [Plane; 8]) -> [Plane; 8] {
    // For adjacent rows a,b,c,d each column result is
    // b ^ c ^ d ^ xtime(a ^ b). Multiplication by x shifts the
    // plane index, with the top plane folded by 0x1b.
    // SAFETY: SHUFFLE requires SSSE3. All other operations use SSE2.
    unsafe {
        let next = v.map(|Plane(x)| {
            Plane(if SHUFFLE {
                _mm_shuffle_epi8(
                    x,
                    _mm_setr_epi8(1, 2, 3, 0, 5, 6, 7, 4, 9, 10, 11, 8, 13, 14, 15, 12),
                )
            } else {
                _mm_or_si128(_mm_srli_epi32::<8>(x), _mm_slli_epi32::<24>(x))
            })
        });
        let sum: [Plane; 8] = core::array::from_fn(|i| v[i] ^ next[i]);
        let [a, b, c, d, e, f, g, h] = sum;
        let double = [h, a ^ h, b, c ^ h, d ^ h, e, f, g];
        core::array::from_fn(|i| {
            let x = sum[i].0;
            let other = if SHUFFLE {
                _mm_shuffle_epi8(
                    x,
                    _mm_setr_epi8(2, 3, 0, 1, 6, 7, 4, 5, 10, 11, 8, 9, 14, 15, 12, 13),
                )
            } else {
                _mm_shufflehi_epi16::<0xb1>(_mm_shufflelo_epi16::<0xb1>(x))
            };
            next[i] ^ Plane(other) ^ double[i]
        })
    }
}

#[inline(always)]
unsafe fn encrypt<const K: usize, const SHUFFLE: bool>(
    key: &Key<K>,
    mut state: [Plane; 8],
) -> [V; 8] {
    // SAFETY: SHUFFLE requires SSSE3, checked by the dispatcher.
    unsafe {
        for (i, &round) in key.rounds[..=Key::<K>::LAST].iter().enumerate().skip(1) {
            state = sbox::substitute(state).map(|Plane(x)| Plane(shift::<SHUFFLE>(x)));
            if i != Key::<K>::LAST {
                state = mix::<SHUFFLE>(state);
            }
            for (j, p) in state.iter_mut().enumerate() {
                let bit = _mm_set1_epi8((1u8 << j) as i8);
                let k = _mm_and_si128(round, bit);
                *p = *p ^ Plane(_mm_cmpeq_epi8(k, _mm_setzero_si128()));
            }
        }
        transpose(state.map(|p| p.0))
    }
}

pub(super) fn expand<const K: usize>(bytes: &[u8; K]) -> Key<K> {
    let mut words = [0; 60];
    super::super::field::schedule(bytes, &mut words);
    let zero = load(&[0; 16]);
    let mut key = Key {
        rounds: [zero; 15],
        powers: [zero; 6],
    };
    for (i, w) in words.as_chunks::<4>().0.iter().enumerate() {
        // The S-box leaves out 0x63. ShiftRows and MixColumns preserve
        // a uniform byte. Fold it into the inverted round-key bits.
        let mask = if i == 0 { 0 } else { 0x9c9c9c9c };
        // SAFETY: four little-endian words are one full vector.
        key.rounds[i] = unsafe { core::mem::transmute::<[u32; 4], V>(w.map(|x| x ^ mask)) };
    }
    // SAFETY: the schedule is no longer needed, and encrypt::<_,false>
    // uses only SSE2 baseline instructions.
    let mut h = [0; 16];
    unsafe {
        core::ptr::write_volatile(&mut words, [0; 60]);
        store(
            &mut h,
            encrypt::<K, false>(&key, transpose([key.rounds[0]; 8]).map(Plane))[0],
        );
    }
    let h = u128::from_be_bytes(h);
    let shifted = (h << 1) ^ (0u128.wrapping_sub(h >> 127) & 0xc2000000000000000000000000000001);
    key.powers[0] = load(&shifted.to_le_bytes());
    key.fill_powers();
    key
}

pub(super) fn apply<const K: usize, const OPEN: bool>(
    key: &Key<K>,
    nonce: [u8; 16],
    aad: [u8; 16],
    aad_len: usize,
    input: &[u8],
    data: &mut [u8],
) -> V {
    if !OPEN {
        data[..input.len()].copy_from_slice(input);
    }
    if is_x86_feature_detected!("ssse3") && is_x86_feature_detected!("aes") {
        // SAFETY: checked above. Expansion used hardware round keys.
        unsafe { aes::<K, OPEN>(key, nonce, aad, aad_len, data) }
    } else if is_x86_feature_detected!("ssse3") && is_x86_feature_detected!("pclmulqdq") {
        // SAFETY: both instructions have been checked.
        unsafe { clmul::<K, OPEN>(key, nonce, aad, aad_len, data) }
    } else if is_x86_feature_detected!("ssse3") {
        // SAFETY: checked at runtime.
        unsafe { shuffle::<K, OPEN>(key, nonce, aad, aad_len, data) }
    } else {
        // SAFETY: baseline SSE2.
        unsafe { crypt::<K, OPEN, false, false, false>(key, nonce, aad, aad_len, data) }
    }
}

#[target_feature(enable = "ssse3,aes")]
fn aes<const K: usize, const OPEN: bool>(
    key: &Key<K>,
    nonce: [u8; 16],
    aad: [u8; 16],
    aad_len: usize,
    data: &mut [u8],
) -> V {
    // SAFETY: this entry point enables SSSE3 and AES.
    unsafe { crypt::<K, OPEN, true, false, true>(key, nonce, aad, aad_len, data) }
}

#[target_feature(enable = "ssse3,pclmulqdq")]
fn clmul<const K: usize, const OPEN: bool>(
    key: &Key<K>,
    nonce: [u8; 16],
    aad: [u8; 16],
    aad_len: usize,
    data: &mut [u8],
) -> V {
    // SAFETY: both extensions enabled here.
    unsafe { crypt::<K, OPEN, true, true, false>(key, nonce, aad, aad_len, data) }
}

#[target_feature(enable = "ssse3")]
fn shuffle<const K: usize, const OPEN: bool>(
    key: &Key<K>,
    nonce: [u8; 16],
    aad: [u8; 16],
    aad_len: usize,
    data: &mut [u8],
) -> V {
    // SAFETY: this entry point enables SSSE3.
    unsafe { crypt::<K, OPEN, true, false, false>(key, nonce, aad, aad_len, data) }
}

#[inline(always)]
unsafe fn crypt<
    const K: usize,
    const OPEN: bool,
    const SHUFFLE: bool,
    const CLMUL: bool,
    const AES: bool,
>(
    key: &Key<K>,
    nonce: [u8; 16],
    aad: [u8; 16],
    aad_len: usize,
    data: &mut [u8],
) -> V {
    let mut hb = [0; 16];
    store(&mut hb, key.powers[0]);
    let h = u128::from_le_bytes(hb);
    let table = if SHUFFLE && !CLMUL {
        // SAFETY: caller checked SSSE3.
        Some(unsafe { ghash::rows(key.powers[0]) })
    } else {
        None
    };
    let mut acc = unsafe { hash::<CLMUL>(&table, h, u128::from_be_bytes(aad)) };
    let length = ((aad_len as u128) << 67) | (data.len() as u128 * 8);
    let mut remaining = data;
    let mut tag = [0; 16];
    // Include J0 and every ciphertext block up to the deframer's bound.
    const MAX_BYTES: usize = super::super::MAX_PAYLOAD;
    const GROUPS: usize = (1 + MAX_BYTES.div_ceil(16)).div_ceil(8);
    assert!(remaining.len() <= MAX_BYTES);
    // Bit planes for eight consecutive public counters, starting at
    // J0. Within a group only the high two bytes of a plane change.
    const COUNTERS: [[u16; 8]; GROUPS] = {
        let mut table = [[0u16; 8]; GROUPS];
        let mut g = 0;
        while g < GROUPS {
            let mut j = 0;
            while j < 8 {
                let ctr = ((8 * g + j + 1) as u16).swap_bytes();
                let mut bit = 0;
                while bit < 8 {
                    table[g][bit] |= ((ctr >> bit) & 0x0101) << j;
                    bit += 1;
                }
                j += 1;
            }
            g += 1;
        }
        table
    };
    let mut base = nonce;
    base[12..].fill(0);
    // SAFETY: baseline SSE2. All counter values fit in two bytes.
    let first = unsafe {
        let v = _mm_xor_si128(load(&base), key.rounds[0]);
        core::array::from_fn::<_, 8, _>(|i| {
            let bit = _mm_set1_epi8((1u8 << i) as i8);
            _mm_cmpeq_epi8(_mm_and_si128(v, bit), bit)
        })
    };
    for (g, group) in COUNTERS.iter().enumerate() {
        let inputs = core::array::from_fn(|i| {
            // SAFETY: XOR a pair of bytes into positions 14 and 15.
            unsafe {
                Plane(_mm_xor_si128(
                    first[i],
                    _mm_slli_si128::<14>(_mm_cvtsi32_si128(i32::from(group[i]))),
                ))
            }
        });
        let blocks = if AES {
            // SAFETY: only called from aes() with hardware round keys.
            unsafe {
                let mut pads: [V; 8] = core::array::from_fn(|i| {
                    let mut iv = nonce;
                    iv[12..].copy_from_slice(&((g * 8 + i + 1) as u32).to_be_bytes());
                    _mm_xor_si128(load(&iv), key.rounds[0])
                });
                for k in &key.rounds[1..Key::<K>::LAST] {
                    for v in &mut pads {
                        *v = _mm_aesenc_si128(*v, *k);
                    }
                }
                pads.map(|v| _mm_aesenclast_si128(v, key.rounds[Key::<K>::LAST]))
            }
        } else {
            // SAFETY: the caller checked SSSE3 when SHUFFLE is set.
            unsafe { encrypt::<K, SHUFFLE>(key, inputs) }
        };
        let start = usize::from(g == 0);
        if start != 0 {
            store(&mut tag, blocks[0]);
        }
        let mut stream = &blocks[start..];
        if CLMUL {
            while remaining.len() >= 64 && stream.len() >= 4 {
                let (head, rest) = remaining.split_first_chunk_mut::<64>().unwrap();
                remaining = rest;
                let dst = head.as_chunks_mut::<16>().0;
                let mut ct = [blocks[0]; 4];
                // SAFETY: the CLMUL entry enables SSSE3 and PCLMULQDQ.
                unsafe {
                    for i in 0..4 {
                        let x = load(&dst[i]);
                        let y = _mm_xor_si128(x, stream[i]);
                        store(&mut dst[i], y);
                        ct[i] = if OPEN { x } else { y };
                    }
                    if remaining.len() <= 1 && stream.len() > 4 {
                        // Fold the final length and optional TLS 1.3 type
                        // into this reduction instead of two serial products.
                        let [a, b, c, d] = ct;
                        let prior = core::mem::transmute::<u128, V>(acc);
                        let len = load(&length.to_be_bytes());
                        let sum = if let [byte] = remaining {
                            let old = *byte;
                            *byte ^= _mm_cvtsi128_si32(stream[4]) as u8;
                            let e = _mm_cvtsi32_si128(i32::from(if OPEN { old } else { *byte }));
                            super::bulk::fold(key, prior, [a, b, c, d, e, len])
                        } else {
                            super::bulk::fold(key, prior, [a, b, c, d, len])
                        };
                        return _mm_xor_si128(load(&tag), super::reverse(sum));
                    }
                    let sum = super::bulk::fold(key, core::mem::transmute::<u128, V>(acc), ct);
                    acc = core::mem::transmute::<V, u128>(sum);
                }
                stream = &stream[4..];
            }
        }
        for pad in stream {
            if remaining.is_empty() {
                break;
            }
            if remaining.len() >= 16 {
                let (block, rest) = remaining.split_first_chunk_mut::<16>().unwrap();
                let x = load(block);
                // SAFETY: SSE2 is enabled on these targets.
                let y = unsafe { _mm_xor_si128(x, *pad) };
                store(block, y);
                let mut ct = [0; 16];
                store(&mut ct, if OPEN { x } else { y });
                acc = unsafe { hash::<CLMUL>(&table, h, acc ^ u128::from_be_bytes(ct)) };
                remaining = rest;
                continue;
            }
            let n = remaining.len();
            let (dst, rest) = remaining.split_at_mut(n);
            remaining = rest;
            let mut buf = [0; 16];
            buf[..n].copy_from_slice(dst);
            let before = u128::from_be_bytes(buf);
            // SAFETY: baseline SSE2 XOR.
            let x = unsafe { _mm_xor_si128(load(&buf), *pad) };
            store(&mut buf, x);
            dst.copy_from_slice(&buf[..n]);
            buf[n..].fill(0);
            let ct = if OPEN {
                before
            } else {
                u128::from_be_bytes(buf)
            };
            acc = unsafe { hash::<CLMUL>(&table, h, acc ^ ct) };
        }
        if remaining.is_empty() {
            break;
        }
    }
    load(
        &(u128::from_be_bytes(tag) ^ unsafe { hash::<CLMUL>(&table, h, acc ^ length) })
            .to_be_bytes(),
    )
}

// SAFETY: CLMUL requires PCLMULQDQ and a populated table requires
// SSSE3. Inline into the chosen target-feature context so shuffles
// remain single instructions even in the AES-NI implementation.
#[inline(always)]
unsafe fn hash<const CLMUL: bool>(table: &Option<ghash::Rows>, h: u128, x: u128) -> u128 {
    if CLMUL {
        // SAFETY: the caller checked PCLMULQDQ.
        unsafe {
            core::mem::transmute::<V, u128>(super::mul(
                core::mem::transmute::<u128, V>(x),
                core::mem::transmute::<u128, V>(h),
            ))
        }
    } else if let Some(t) = table {
        // SAFETY: the caller checked SSSE3.
        unsafe { ghash::shuffled(t, x) }
    } else {
        ghash::mul(h, x)
    }
}
