//! SHA-1 for UUID v5 only. Consume the 16-byte namespace and name without
//! concatenation and emit only the first 128 bits of the final digest.

const INITIAL: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];

#[inline]
fn copy<const FOLD: bool>(out: &mut [u8], name: &[u8]) {
    out.copy_from_slice(name);
    if FOLD {
        out.make_ascii_lowercase();
    }
}

#[inline]
pub(super) fn digest<const FOLD: bool>(namespace: &[u8; 16], name: &[u8]) -> [u8; 16] {
    let mut state = INITIAL;
    let mut block = [0u8; 64];
    block[..16].copy_from_slice(namespace);
    let bits = (name.len() as u64).wrapping_add(16).wrapping_mul(8);
    if let Ok(standard) = <&[u8; 16]>::try_from(name) {
        // ITGmania GUIDs normally occupy exactly sixteen ASCII bytes.
        copy::<FOLD>(&mut block[16..32], standard);
        block[32] = 0x80;
    } else {
        let used = if name.len() < 48 {
            let end = 16 + name.len();
            copy::<FOLD>(&mut block[16..end], name);
            end
        } else {
            copy::<FOLD>(&mut block[16..], &name[..48]);
            compress(&mut state, &block);
            let (full, tail) = name[48..].as_chunks::<64>();
            for chunk in full {
                if FOLD {
                    copy::<true>(&mut block, chunk);
                    compress(&mut state, &block);
                } else {
                    compress(&mut state, chunk);
                }
            }
            block = [0; 64];
            copy::<FOLD>(&mut block[..tail.len()], tail);
            tail.len()
        };
        block[used] = 0x80;
        if used >= 56 {
            compress(&mut state, &block);
            block = [0; 64];
        }
    }
    block[56..].copy_from_slice(&bits.to_be_bytes());
    compress(&mut state, &block);
    let mut result = [0; 16];
    for (out, n) in result.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        *out = n.to_be_bytes();
    }
    result
}

fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
    let [mut a, mut b, mut c, mut d, mut e] = *state;
    let mut w = [0u32; 16];
    for (n, chunk) in w.iter_mut().zip(block.as_chunks::<4>().0) {
        *n = u32::from_be_bytes(*chunk);
    }

    // Expand each phase with constant indices into a rolling 16-word schedule.
    // The following word replaces the oldest only after its last use.
    macro_rules! phase {
        ($base:expr, $k:expr, $mix:expr, $($offset:literal),+) => {
            $({
                const I: usize = $base + $offset;
                if I >= 16 {
                    w[I & 15] = (w[(I + 13) & 15] ^ w[(I + 8) & 15]
                        ^ w[(I + 2) & 15] ^ w[I & 15]).rotate_left(1);
                }
                let t = a.rotate_left(5)
                    .wrapping_add($mix)
                    .wrapping_add(e)
                    .wrapping_add($k)
                    .wrapping_add(w[I & 15]);
                e = d;
                d = c;
                c = b.rotate_left(30);
                b = a;
                a = t;
            })+
        };
    }
    macro_rules! rounds {
        ($base:expr,$k:expr,$mix:expr) => {
            phase!(
                $base, $k, $mix, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18,
                19
            );
        };
    }

    rounds!(0, 0x5a827999, d ^ (b & (c ^ d)));
    rounds!(20, 0x6ed9eba1, b ^ c ^ d);
    rounds!(40, 0x8f1bbcdc, (b & c) | (d & (b | c)));
    rounds!(60, 0xca62c1d6, b ^ c ^ d);
    for (x, y) in state.iter_mut().zip([a, b, c, d, e]) {
        *x = x.wrapping_add(y);
    }
}
