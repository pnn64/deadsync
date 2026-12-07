//! Independent reference for dependency-free byte scans.
use deadlib_text::bytes;

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn check(data: &[u8], a: u8, b: u8, c: u8) {
    assert_eq!(bytes::find(a, data), memchr::memchr(a, data));
    assert_eq!(bytes::find2(a, b, data), memchr::memchr2(a, b, data));
    assert_eq!(bytes::find3(a, b, c, data), memchr::memchr3(a, b, c, data));
    assert_eq!(bytes::rfind(a, data), memchr::memrchr(a, data));
    assert_eq!(bytes::count(a, data), memchr::memchr_iter(a, data).count());
    assert!(bytes::matches(a, data).eq(memchr::memchr_iter(a, data)));
    assert!(bytes::matches2(a, b, data).eq(memchr::memchr2_iter(a, b, data)));
    let set = [a, b, c, 0, 255];
    assert_eq!(
        bytes::find_any(set, data),
        data.iter().position(|x| set.contains(x))
    );
    assert!(
        bytes::matches_any(set, data).eq(data
            .iter()
            .enumerate()
            .filter(|(_, x)| set.contains(x))
            .map(|(i, _)| i))
    );
}

#[test]
fn arbitrary_bytes_lengths_and_unaligned_slices() {
    let mut rng = 0x1b2f_4820_6f93_143du64;
    let mut input = [0u8; 640];
    for alignment in 0..64 {
        for len in 0..=512 {
            for b in &mut input {
                *b = next(&mut rng) as u8;
            }
            let data = &input[alignment..alignment + len];
            let a = next(&mut rng) as u8;
            let b = next(&mut rng) as u8;
            let c = next(&mut rng) as u8;
            check(data, a, b, c);
            // Delimiter duplicates must not produce duplicates in the iterator.
            check(data, a, a, a);
        }
    }
}

#[test]
fn every_lane_and_boundary_with_single_match_and_miss() {
    let lengths = [
        0, 1, 7, 8, 9, 15, 16, 17, 31, 32, 33, 47, 48, 63, 64, 65, 127, 128, 129, 255, 256, 257,
        511, 512, 513, 1024,
    ];
    let mut input = vec![0x55; 1152];
    for alignment in [0, 1, 7, 15, 16, 31, 32, 63] {
        for len in lengths {
            let data = &mut input[alignment..alignment + len];
            check(data, 0, 0xfe, 0xfc);
            for at in 0..len {
                data[at] = 0;
                check(data, 0, 0xfe, 0xfc);
                data[at] = 0x55;
            }
        }
    }
}

#[test]
fn dense_and_sparse_iterators_resume_count_correctly() {
    for len in [
        0, 1, 7, 8, 15, 16, 17, 31, 32, 33, 64, 128, 255, 256, 257, 4096,
    ] {
        let input: Vec<_> = (0..len)
            .map(|i| if i % 3 == 0 { b'\n' } else { b'x' })
            .collect();
        let expected: Vec<_> = memchr::memchr_iter(b'\n', &input).collect();
        for skip in [0, 1, 2, 5, 17, 29] {
            let mut it = bytes::matches(b'\n', &input);
            assert_eq!(
                it.by_ref().take(skip).collect::<Vec<_>>(),
                expected[..skip.min(expected.len())]
            );
            let remaining = expected.len().saturating_sub(skip);
            let (lower, upper) = it.size_hint();
            assert!(lower <= remaining && upper.unwrap() >= remaining);
            assert_eq!(it.clone().count(), remaining);
            assert!(
                it.by_ref()
                    .eq(expected[skip.min(expected.len())..].iter().copied())
            );
            assert_eq!(it.next(), None);
            assert_eq!(it.next(), None);
        }
        assert_eq!(bytes::find_any([], &input), None);
        assert_eq!(bytes::matches_any([], &input).count(), 0);
        assert_eq!(
            bytes::matches2(b'x', b'x', &input).count(),
            memchr::memchr_iter(b'x', &input).count()
        );
    }
}

#[test]
fn bounded_substrings_match_memmem_for_all_lengths_and_alignments() {
    let mut rng = 0x83d2_a7e1_ac30_23f9u64;
    let mut input = [0u8; 1100];
    let mut needle = [0u8; 16];
    for alignment in [0, 1, 7, 15, 31, 63] {
        for len in [
            0, 1, 2, 7, 8, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 255, 256, 257, 511, 512, 513,
            1024,
        ] {
            let data = &mut input[alignment..alignment + len];
            for n in 0..=16 {
                for b in data.iter_mut() {
                    *b = (next(&mut rng) % 5) as u8;
                }
                for b in &mut needle {
                    *b = (next(&mut rng) % 5) as u8;
                }
                let pat = &needle[..n];
                assert_eq!(
                    bytes::find_short(data, pat),
                    memchr::memmem::find(data, pat)
                );
                if n <= len {
                    for at in [0, (len - n) / 2, len - n] {
                        data[at..at + n].copy_from_slice(pat);
                        assert_eq!(
                            bytes::find_short(data, pat),
                            memchr::memmem::find(data, pat)
                        );
                    }
                }
            }
        }
    }
    // Dense almost-matching Lua long-bracket terminators, including all
    // supported equals counts and overlap with a following valid terminator.
    for equals in 0..=14 {
        let mut pattern = vec![b'='; equals + 2];
        pattern[0] = b']';
        pattern[equals + 1] = b']';
        let mut hay = Vec::new();
        for run in 0..2048 {
            hay.push(b']');
            hay.extend(std::iter::repeat_n(b'=', (equals + 1 + run % 2) % 16));
            hay.push(b']');
        }
        assert_eq!(
            bytes::find_short(&hay, &pattern),
            memchr::memmem::find(&hay, &pattern)
        );
        hay.extend_from_slice(&pattern);
        assert_eq!(
            bytes::find_short(&hay, &pattern),
            memchr::memmem::find(&hay, &pattern)
        );
    }
}
