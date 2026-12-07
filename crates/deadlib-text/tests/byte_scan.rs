use deadlib_text::bytes;

#[test]
fn unaligned_short_slices_never_read_outside_bounds() {
    for alignment in [0, 1, 7, 15] {
        for len in 0..=65 {
            let mut data = vec![0x44; alignment + len];
            let slice = &mut data[alignment..];
            for at in 0..len {
                slice[at] = 0xff;
                assert_eq!(bytes::find(0xff, slice), Some(at));
                assert_eq!(bytes::find2(0xfe, 0xff, slice), Some(at));
                assert_eq!(bytes::rfind(0xff, slice), Some(at));
                assert_eq!(bytes::matches(0xff, slice).collect::<Vec<_>>(), [at]);
                assert_eq!(bytes::count(0xff, slice), 1);
                slice[at] = 0x44;
            }
            assert_eq!(bytes::find(0xff, slice), None);
            assert_eq!(bytes::rfind(0xff, slice), None);
        }
    }
}

#[test]
fn short_patterns_and_exact_word_masks() {
    for n in 0..=16 {
        let needle = vec![b'='; n];
        let mut data = vec![b'x'; 45];
        data.extend_from_slice(&needle);
        assert_eq!(
            bytes::find_short(&data, &needle),
            Some(if n == 0 { 0 } else { 45 })
        );
    }
    for byte in 0..=255u8 {
        let mut data = [byte.wrapping_add(1); 15];
        for at in 0..15 {
            data[at] = byte;
            assert_eq!(bytes::find(byte, &data), Some(at));
            assert_eq!(bytes::rfind(byte, &data), Some(at));
            assert_eq!(bytes::count(byte, &data), 1);
            data[at] = byte.wrapping_add(1);
        }
    }
}
