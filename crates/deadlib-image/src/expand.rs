//! Widening packed pixels to RGBA8 without a second raster.

/// Pixels appended per step.
const RUN: usize = 64;
/// Pixels converted from a stack copy once this few are left.
const HEAD: usize = 16;

/// Expand the packed `N`-byte pixels at `pixels[start..]` to four bytes each.
///
/// `convert` receives a run of input pixels and the output for the same
/// pixels, and must fill all of it. The vector does not reallocate if its
/// capacity already holds the result.
#[inline(always)]
pub fn expand_in_place<const N: usize>(
    pixels: &mut Vec<u8>,
    start: usize,
    convert: impl Fn(&[u8], &mut [u8]),
) {
    const { assert!(N > 0 && N < 4) };
    let count = (pixels.len() - start) / N;
    // Four bytes per pixel, the output from this pixel on lies past all of
    // the input. Appending it avoids filling the new storage twice.
    let mut left = (count * N).div_ceil(4);
    pixels.resize(start + left * 4, 0);
    for first in (left..count).step_by(RUN) {
        let run = RUN.min(count - first);
        let mut output = [0; RUN * 4];
        convert(
            &pixels[start + first * N..][..run * N],
            &mut output[..run * 4],
        );
        pixels.extend_from_slice(&output[..run * 4]);
    }
    // The same split of what is left, whose output overwrites used input.
    let pixels = &mut pixels[start..];
    while left > HEAD {
        let first = (left * N).div_ceil(4);
        let (input, output) = pixels[..left * 4].split_at_mut(first * 4);
        convert(&input[first * N..left * N], output);
        left = first;
    }
    let mut head = [0; HEAD * 4];
    let input = &mut head[..left * N];
    input.copy_from_slice(&pixels[..left * N]);
    convert(input, &mut pixels[..left * 4]);
}

/// Convert packed RGB8 to opaque RGBA8.
#[inline(always)]
pub fn rgb_to_rgba(rgb: &[u8], rgba: &mut [u8]) {
    let output = rgba.as_chunks_mut::<4>().0;
    let Some((last, output)) = output.split_last_mut() else {
        return;
    };
    // Every pixel but the last can be read as a whole word. The extra byte
    // is the next pixel's red, which the alpha replaces.
    for (output, input) in output.iter_mut().zip(rgb.windows(4).step_by(3)) {
        let &[r, g, b, next] = input else {
            unreachable!("four-byte window")
        };
        let word = u32::from_le_bytes([r, g, b, next]) | 0xff00_0000;
        *output = word.to_le_bytes();
    }
    if let Some(&[r, g, b]) = rgb.last_chunk() {
        *last = [r, g, b, 255];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check<const N: usize>(
        convert: impl Fn(&[u8], &mut [u8]) + Copy,
        pixel: impl Fn([u8; N]) -> [u8; 4],
    ) {
        for count in (0..200).chain([1023, 1024, 4097]) {
            let input: Vec<u8> = (0..count * N).map(|i| (i * 167 + i / 251) as u8).collect();
            let expected: Vec<u8> = input
                .as_chunks::<N>()
                .0
                .iter()
                .flat_map(|&value| pixel(value))
                .collect();
            for start in [0, 5] {
                let mut actual = Vec::with_capacity(start + count * 4);
                actual.resize(start, 0xa5);
                actual.extend_from_slice(&input);
                let storage = actual.as_ptr();
                expand_in_place::<N>(&mut actual, start, convert);
                assert_eq!(actual[start..], expected, "{N} bytes, {count} pixels");
                assert!(actual[..start].iter().all(|&byte| byte == 0xa5));
                assert_eq!(actual.as_ptr(), storage);
            }
        }
    }

    #[test]
    fn in_place_expansion_reads_every_pixel_before_overwriting_it() {
        check::<3>(rgb_to_rgba, |[r, g, b]| [r, g, b, 255]);
        check::<2>(
            |input, output| {
                for (output, &[v, a]) in output
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(input.as_chunks::<2>().0)
                {
                    *output = [v, v, v, a];
                }
            },
            |[v, a]| [v, v, v, a],
        );
        check::<1>(
            |input, output| {
                for (output, &v) in output.as_chunks_mut::<4>().0.iter_mut().zip(input) {
                    *output = [v, !v, v ^ 0x55, 7];
                }
            },
            |[v]| [v, !v, v ^ 0x55, 7],
        );
    }
}
