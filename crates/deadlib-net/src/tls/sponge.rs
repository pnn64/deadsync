//! FIPS 202 Keccak-f[1600]. Only the byte-aligned functions used by
//! ML-KEM and ML-DSA are exposed. A SHAKE reader can squeeze multiple rate blocks.
#[cfg(target_arch = "x86_64")]
#[path = "sponge4.rs"]
pub(super) mod four;
pub(super) const RC: [u64; 24] = [
    0x1,
    0x8082,
    0x800000000000808a,
    0x8000000080008000,
    0x808b,
    0x80000001,
    0x8000000080008081,
    0x8000000000008009,
    0x8a,
    0x88,
    0x80008009,
    0x8000000a,
    0x8000808b,
    0x800000000000008b,
    0x8000000000008089,
    0x8000000000008003,
    0x8000000000008002,
    0x8000000000000080,
    0x800a,
    0x800000008000000a,
    0x8000000080008081,
    0x8000000000008080,
    0x80000001,
    0x8000000080008008,
];

#[inline(always)]
fn chi([a, b, c, d, e]: [u64; 5]) -> [u64; 5] {
    [
        a ^ (!b & c),
        b ^ (!c & d),
        c ^ (!d & e),
        d ^ (!e & a),
        e ^ (!a & b),
    ]
}

#[inline(never)]
fn permute(state: &mut [u64; 25]) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("bmi1") && std::is_x86_feature_detected!("bmi2") {
        // SAFETY: checked both feature bits above.
        return unsafe { bmi(state) };
    }
    rounds(state)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "bmi1,bmi2")]
unsafe fn bmi(state: &mut [u64; 25]) {
    rounds(state)
}
#[inline(always)]
fn rounds(state: &mut [u64; 25]) {
    let mut a = *state;
    for rc in RC {
        let c: [u64; 5] =
            core::array::from_fn(|i| a[i] ^ a[i + 5] ^ a[i + 10] ^ a[i + 15] ^ a[i + 20]);
        let d: [u64; 5] = core::array::from_fn(|i| c[(i + 4) % 5] ^ c[(i + 1) % 5].rotate_left(1));
        // Fold theta into rho and pi. Each row of the permutation
        // selects exactly one word from each input column.
        macro_rules! row {
            ($($i:literal:$r:literal),*)=>{chi([$((a[$i]^d[$i%5]).rotate_left($r)),*])};
        }
        let rows = [
            row!(0:0,6:44,12:43,18:21,24:14),
            row!(3:28,9:20,10:3,16:45,22:61),
            row!(1:1,7:6,13:25,19:8,20:18),
            row!(4:27,5:36,11:10,17:15,23:56),
            row!(2:62,8:55,14:39,15:41,21:2),
        ];
        a.copy_from_slice(rows.as_flattened());
        a[0] ^= rc;
    }
    *state = a;
}

pub(super) struct Sponge<const RATE: usize>([u64; 25]);
impl<const RATE: usize> Drop for Sponge<RATE> {
    fn drop(&mut self) {
        // SAFETY: this is an initialized, exclusively owned array.
        unsafe { core::ptr::write_volatile(&mut self.0, [0; 25]) }
    }
}
impl<const RATE: usize> Sponge<RATE> {
    #[inline]
    fn new(input: &[u8], suffix: u8) -> Self {
        let mut state = Self([0; 25]);
        state.pad(input, suffix);
        state
    }
    #[inline]
    fn pad(&mut self, input: &[u8], suffix: u8) {
        let (blocks, tail) = input.as_chunks::<RATE>();
        for block in blocks {
            self.absorb(block);
            permute(&mut self.0);
        }
        let mut last = [0; RATE];
        last[..tail.len()].copy_from_slice(tail);
        last[tail.len()] = suffix;
        last[RATE - 1] |= 128;
        self.absorb(&last);
    }
    #[inline(always)]
    fn absorb(&mut self, block: &[u8; RATE]) {
        for (word, bytes) in self.0.iter_mut().zip(block.as_chunks::<8>().0) {
            *word ^= u64::from_le_bytes(*bytes);
        }
    }
    #[inline]
    pub(super) fn squeeze<const N: usize>(&mut self) -> [u8; N] {
        const {
            assert!(N <= RATE && N.is_multiple_of(8) && RATE.is_multiple_of(8) && RATE <= 200);
        }
        permute(&mut self.0);
        let mut output = [0; N];
        for (dst, word) in output.as_chunks_mut::<8>().0.iter_mut().zip(&self.0) {
            *dst = word.to_le_bytes();
        }
        output
    }
}

pub(super) fn h(input: &[u8]) -> [u8; 32] {
    Sponge::<136>::new(input, 6).squeeze()
}
pub(super) fn g(input: &[u8]) -> [u8; 64] {
    Sponge::<72>::new(input, 6).squeeze()
}
pub(super) fn shake256<const N: usize>(input: &[u8]) -> [u8; N] {
    Sponge::<136>::new(input, 31).squeeze()
}
impl Sponge<136> {
    pub(super) fn shake256(input: &[u8]) -> Self {
        Self::new(input, 31)
    }
    // ML-DSA hashes a fixed prefix and an arbitrary message. Absorb
    // complete blocks directly, copying at most two partial blocks.
    pub(super) fn prefixed<const N: usize>(prefix: &[u8], message: &[u8]) -> [u8; N] {
        let mut state = Self([0; 25]);
        let mut first = [0; 136];
        let n = prefix.len();
        first[..n].copy_from_slice(prefix);
        if message.len() < 136 - n {
            first[n..n + message.len()].copy_from_slice(message);
            first[n + message.len()] = 31;
            first[135] |= 128;
            state.absorb(&first);
            return state.squeeze();
        }
        first[n..].copy_from_slice(&message[..136 - n]);
        state.absorb(&first);
        permute(&mut state.0);
        state.pad(&message[136 - n..], 31);
        state.squeeze()
    }
}
impl Sponge<168> {
    pub(super) fn shake128(input: &[u8]) -> Self {
        Self::new(input, 31)
    }
    pub(super) fn block(&mut self) -> [u8; 168] {
        self.squeeze()
    }
}
