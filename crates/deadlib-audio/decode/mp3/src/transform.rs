use super::tables;
use std::f64::consts::{FRAC_1_SQRT_2, PI};
use std::sync::LazyLock;

static DCT_9: LazyLock<[[[f64; 4]; 2]; 4]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let angle = PI * (i as f64 + 0.5) / 9.0;
        [
            std::array::from_fn(|k| (angle * (2 * k + 2) as f64).cos()),
            std::array::from_fn(|k| (angle * (2 * k + 1) as f64).cos()),
        ]
    })
});

// Lee's DCT-II decomposition. Split symmetric inputs into even and odd
// frequency coefficients. Adjacent odd terms combine by the cosine sum identity.
#[inline(always)]
fn dct_split<const N: usize, const HALF: usize>(
    input: &[f64; N],
    weights: &[f64; HALF],
    inner: impl Fn(&[f64; HALF]) -> [f64; HALF],
) -> [f64; N] {
    let even = inner(&std::array::from_fn(|i| input[i] + input[N - 1 - i]));
    let odd = inner(&std::array::from_fn(|i| {
        (input[i] - input[N - 1 - i]) * weights[i]
    }));
    let mut output = [0.0; N];
    for (i, (&even, pair)) in even.iter().zip(odd.windows(2)).enumerate() {
        output[2 * i] = even;
        output[2 * i + 1] = pair[0] + pair[1];
    }
    output[N - 2] = even[HALF - 1];
    output[N - 1] = odd[HALF - 1];
    output
}

#[inline(always)]
fn dct2(input: &[f64; 2]) -> [f64; 2] {
    [input[0] + input[1], (input[0] - input[1]) * FRAC_1_SQRT_2]
}

#[inline(always)]
fn dct4(input: &[f64; 4]) -> [f64; 4] {
    dct_split(input, &tables::DCT_WEIGHTS_4, dct2)
}

#[inline(always)]
fn dct8(input: &[f64; 8]) -> [f64; 8] {
    dct_split(input, &tables::DCT_WEIGHTS_8, dct4)
}

#[inline(always)]
fn dct16(input: &[f64; 16]) -> [f64; 16] {
    dct_split(input, &tables::DCT_WEIGHTS_16, dct8)
}

#[inline(always)]
pub(super) fn synthesis(input: &[f64; 32], output: &mut [f64; 64]) {
    let dct = dct_split(input, &tables::DCT_WEIGHTS_32, dct16);
    // The MPEG matrix reads DCT-II coefficients 16..80. Extend the
    // computed 0..32 range using cosine reflection and periodicity.
    output[..16].copy_from_slice(&dct[16..]);
    output[16] = 0.0;
    for (destination, sample) in output[17..48].iter_mut().zip(dct[1..].iter().rev()) {
        *destination = -*sample;
    }
    for (destination, sample) in output[48..].iter_mut().zip(dct) {
        *destination = -sample;
    }
}

#[inline(always)]
fn dct9(input: &[f64; 9], coefficients: &[[[f64; 4]; 2]; 4]) -> [f64; 9] {
    // Pair the four mirrored samples. The center contributes only to
    // even coefficients, with alternating sign and unit magnitude.
    let center = input[4];
    let mut dc = center;
    let mut even = [-center, center, -center, center];
    let mut odd = [0.0; 4];
    for (i, [even_weights, odd_weights]) in coefficients.iter().enumerate() {
        let sum = input[i] + input[8 - i];
        let difference = input[i] - input[8 - i];
        dc += sum;
        for k in 0..4 {
            even[k] += sum * even_weights[k];
            odd[k] += difference * odd_weights[k];
        }
    }
    [
        dc, odd[0], even[0], odd[1], even[1], odd[2], even[2], odd[3], even[3],
    ]
}

pub(super) fn imdct_long(input: &[f64; 18], window: &[f64; 36], output: &mut [f64; 36]) {
    // Scaling the input then adding adjacent DCT-II outputs gives DCT-IV.
    let coefficients = &*DCT_9;
    let scaled: [f64; 18] = std::array::from_fn(|i| input[i] * tables::DCT_WEIGHTS_36[i]);
    let dct = dct_split(&scaled, &tables::DCT_WEIGHTS_18, |half| {
        dct9(half, coefficients)
    });
    let mut dct_iv = [0.0; 18];
    for (value, pair) in dct_iv.iter_mut().zip(dct.windows(2)) {
        *value = pair[0] + pair[1];
    }
    dct_iv[17] = dct[17];

    // Unfold the 18 unique values into the 36-sample inverse MDCT.
    for (destination, sample) in output[..9].iter_mut().zip(&dct_iv[9..]) {
        *destination = *sample;
    }
    for (destination, sample) in output[9..27].iter_mut().zip(dct_iv.iter().rev()) {
        *destination = -*sample;
    }
    for (destination, sample) in output[27..].iter_mut().zip(dct_iv) {
        *destination = -sample;
    }
    for (value, &weight) in output.iter_mut().zip(window) {
        *value *= weight;
    }
}

#[cfg(test)]
mod tests {
    use super::{PI, imdct_long, synthesis};

    #[test]
    fn factorized_transforms_match_direct_mpeg_equations() {
        for basis in 0..32 {
            let input = std::array::from_fn(|i| if i == basis { 1.0 } else { 0.0 });
            let mut actual = [0.0; 64];
            synthesis(&input, &mut actual);
            for (i, sample) in actual.into_iter().enumerate() {
                let expected = (PI / 64.0 * ((16 + i) * (2 * basis + 1)) as f64).cos();
                assert!((sample - expected).abs() < 1e-12, "synthesis {basis}, {i}");
            }
        }
        for basis in 0..18 {
            let input = std::array::from_fn(|i| if i == basis { 1.0 } else { 0.0 });
            let mut actual = [0.0; 36];
            imdct_long(&input, &[1.0; 36], &mut actual);
            for (i, sample) in actual.into_iter().enumerate() {
                let expected = (PI / 72.0 * ((2 * i + 19) * (2 * basis + 1)) as f64).cos();
                assert!((sample - expected).abs() < 1e-12, "IMDCT {basis}, {i}");
            }
        }
    }
}
