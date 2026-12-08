use super::{Block, K, State};

#[inline(always)]
fn sigma0(x: u32) -> u32 {
    x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3)
}
#[inline(always)]
fn sigma1(x: u32) -> u32 {
    x.rotate_right(17) ^ x.rotate_right(19) ^ (x >> 10)
}
#[inline(always)]
fn sum0(x: u32) -> u32 {
    x.rotate_right(2) ^ x.rotate_right(13) ^ x.rotate_right(22)
}
#[inline(always)]
fn sum1(x: u32) -> u32 {
    x.rotate_right(6) ^ x.rotate_right(11) ^ x.rotate_right(25)
}

// Rotate the identifiers instead of shifting the eight live words each round.
// The next round overwrites only d and h, independent of storage order.
macro_rules! round {
    ($a:ident,$b:ident,$c:ident,$d:ident,$e:ident,$f:ident,$g:ident,$h:ident,$wk:expr) => {{
        let t = $h
            .wrapping_add($wk)
            .wrapping_add(sum1($e))
            .wrapping_add($g ^ ($e & ($f ^ $g)));
        let m = ($a & $b) | ($c & ($a | $b));
        $d = $d.wrapping_add(t);
        $h = t.wrapping_add(sum0($a)).wrapping_add(m);
    }};
}

macro_rules! rounds8 {
    ($a:ident,$b:ident,$c:ident,$d:ident,$e:ident,$f:ident,$g:ident,$h:ident,$word:ident,$i:expr) => {
        round!($a, $b, $c, $d, $e, $f, $g, $h, $word!($i));
        round!($h, $a, $b, $c, $d, $e, $f, $g, $word!($i + 1));
        round!($g, $h, $a, $b, $c, $d, $e, $f, $word!($i + 2));
        round!($f, $g, $h, $a, $b, $c, $d, $e, $word!($i + 3));
        round!($e, $f, $g, $h, $a, $b, $c, $d, $word!($i + 4));
        round!($d, $e, $f, $g, $h, $a, $b, $c, $word!($i + 5));
        round!($c, $d, $e, $f, $g, $h, $a, $b, $word!($i + 6));
        round!($b, $c, $d, $e, $f, $g, $h, $a, $word!($i + 7));
    };
}

#[inline(always)]
fn accumulate(state: &mut State, words: State) {
    for (s, w) in state.iter_mut().zip(words) {
        *s = s.wrapping_add(w);
    }
}

#[inline(always)]
// The terminal schedule stores are dead; the optimizer removes them.
#[allow(unused_assignments)]
pub(super) fn block(state: &mut State, input: &Block) {
    let mut w =
        core::array::from_fn::<_, 16, _>(|i| u32::from_be_bytes(input.as_chunks::<4>().0[i]));
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    macro_rules! load {
        ($i:expr) => {
            w[$i].wrapping_add(K[$i])
        };
    }
    macro_rules! expand {
        ($i:expr) => {{
            let v = w[$i & 15]
                .wrapping_add(sigma0(w[($i + 1) & 15]))
                .wrapping_add(w[($i + 9) & 15])
                .wrapping_add(sigma1(w[($i + 14) & 15]));
            w[$i & 15] = v;
            v.wrapping_add(K[$i])
        }};
    }
    rounds8!(a, b, c, d, e, f, g, h, load, 0);
    rounds8!(a, b, c, d, e, f, g, h, load, 8);
    rounds8!(a, b, c, d, e, f, g, h, expand, 16);
    rounds8!(a, b, c, d, e, f, g, h, expand, 24);
    rounds8!(a, b, c, d, e, f, g, h, expand, 32);
    rounds8!(a, b, c, d, e, f, g, h, expand, 40);
    rounds8!(a, b, c, d, e, f, g, h, expand, 48);
    rounds8!(a, b, c, d, e, f, g, h, expand, 56);
    accumulate(state, [a, b, c, d, e, f, g, h]);
}

// The vector schedule backend builds W[t] + K[t] in advance. These rounds
// consume that schedule without repeating scalar additions or indexing.
#[inline(always)]
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub(super) fn scheduled(state: &mut State, wk: &[u32; 64]) {
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    macro_rules! load {
        ($i:expr) => {
            wk[$i]
        };
    }
    rounds8!(a, b, c, d, e, f, g, h, load, 0);
    rounds8!(a, b, c, d, e, f, g, h, load, 8);
    rounds8!(a, b, c, d, e, f, g, h, load, 16);
    rounds8!(a, b, c, d, e, f, g, h, load, 24);
    rounds8!(a, b, c, d, e, f, g, h, load, 32);
    rounds8!(a, b, c, d, e, f, g, h, load, 40);
    rounds8!(a, b, c, d, e, f, g, h, load, 48);
    rounds8!(a, b, c, d, e, f, g, h, load, 56);
    accumulate(state, [a, b, c, d, e, f, g, h]);
}

pub(super) fn compress(state: &mut State, blocks: &[Block]) {
    for input in blocks {
        block(state, input);
    }
}
