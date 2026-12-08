use super::{Block, K, State};
use core::arch::aarch64::*;

#[target_feature(enable = "sha2")]
pub(super) fn sha(state: &mut State, blocks: &[Block]) {
    // The loads/stores cover the two halves of the state and four quarters
    // of each complete block; round constants are read in four-word groups.
    let mut abcd = unsafe { vld1q_u32(state.as_ptr()) };
    let mut efgh = unsafe { vld1q_u32(state.as_ptr().add(4)) };
    for block in blocks {
        let save_abcd = abcd;
        let save_efgh = efgh;
        let mut words: [uint32x4_t; 4] = core::array::from_fn(|i| {
            let bytes = unsafe { vld1q_u8(block.as_ptr().add(i * 16)) };
            #[cfg(target_endian = "little")]
            let bytes = vrev32q_u8(bytes);
            vreinterpretq_u32_u8(bytes)
        });
        macro_rules! rounds {
            ($i:expr,$w:expr) => {{
                let wk = vaddq_u32($w, unsafe { vld1q_u32(K.as_ptr().add($i)) });
                let previous = abcd;
                abcd = vsha256hq_u32(abcd, efgh, wk);
                efgh = vsha256h2q_u32(efgh, previous, wk);
            }};
        }
        macro_rules! expand {
            ($i:expr,$j:expr) => {{
                words[$j] = vsha256su1q_u32(
                    vsha256su0q_u32(words[$j], words[($j + 1) & 3]),
                    words[($j + 2) & 3],
                    words[($j + 3) & 3],
                );
                rounds!($i, words[$j]);
            }};
        }
        rounds!(0, words[0]);
        rounds!(4, words[1]);
        rounds!(8, words[2]);
        rounds!(12, words[3]);
        expand!(16, 0);
        expand!(20, 1);
        expand!(24, 2);
        expand!(28, 3);
        expand!(32, 0);
        expand!(36, 1);
        expand!(40, 2);
        expand!(44, 3);
        expand!(48, 0);
        expand!(52, 1);
        expand!(56, 2);
        expand!(60, 3);
        abcd = vaddq_u32(abcd, save_abcd);
        efgh = vaddq_u32(efgh, save_efgh);
    }
    unsafe {
        vst1q_u32(state.as_mut_ptr(), abcd);
        vst1q_u32(state.as_mut_ptr().add(4), efgh);
    }
}
