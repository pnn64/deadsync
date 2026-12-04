use deadlib_text::{Decimal, cmp_ignore_ascii_case, contains_ignore_ascii_case, parse_ascii_u32};

#[test]
fn decimal_matches_standard_formatting() {
    let mut buffer = Decimal::new();
    for n in 0..=u64::from(u16::MAX) {
        assert_eq!(buffer.unsigned(n), n.to_string());
        assert_eq!(buffer.signed(-(n as i64)), (-(n as i64)).to_string());
    }
    for digits in 1..=19 {
        let power = 10_u64.pow(digits);
        for n in [power - 1, power, power + 1] {
            assert_eq!(buffer.unsigned(n), n.to_string());
        }
    }
    for i in [i64::MIN, i64::MAX] {
        assert_eq!(buffer.signed(i), i.to_string());
    }
    for i in [0_u64, 42, u64::MAX - 1, u64::MAX] {
        assert_eq!(buffer.unsigned(i), i.to_string());
    }
}

#[test]
fn parses_exactly_the_ascii_u32_domain() {
    for (input, expected) in [
        ("", None),
        ("+1", None),
        ("-1", None),
        ("1 ", None),
        ("123\n", None),
        ("１２３", None),
        ("99999", Some(99_999)),
        ("4294967295", Some(u32::MAX)),
        ("4294967296", None),
        ("99999999999999999999999999999", None),
        ("00000000000000000000000000000", Some(0)),
        ("00000000000000000004294967295", Some(u32::MAX)),
        ("00000000000000000004294967296", None),
    ] {
        assert_eq!(parse_ascii_u32(input.as_bytes()), expected, "{input:?}");
    }
    for value in 0..=9_999 {
        let digits = format!("{value:04}");
        assert_eq!(parse_ascii_u32(digits.as_bytes()), Some(value));
    }
    for position in 0..4 {
        for byte in 0..=u8::MAX {
            let mut digits = *b"0939";
            digits[position] = byte;
            let expected = byte
                .is_ascii_digit()
                .then(|| str::from_utf8(&digits).unwrap().parse::<u32>().unwrap());
            assert_eq!(parse_ascii_u32(&digits), expected, "{digits:?}");
        }
    }
}

#[test]
fn ascii_order_and_search_match_byte_references() {
    let texts = [
        "",
        "a",
        "A",
        "Z",
        "_",
        "Äé",
        "äé",
        "Zé",
        "[z]",
        "Dance/Left",
        "dance/LEFT",
        "Dance/Left Tap Note.png",
        "dance/LEFT tap note.PNG",
        "Dance/Right Tap Note.png",
        "Dance/Left Tap Note 1x2.png",
        "Dance/Left Tap Note 2x1.png",
        "Dance/Left Tap Note 2x1",
    ];
    for a in texts {
        for b in texts {
            assert_eq!(
                cmp_ignore_ascii_case(a, b),
                a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()),
            );
            let expected = b.is_empty()
                || a.as_bytes()
                    .windows(b.len())
                    .any(|window| window.eq_ignore_ascii_case(b.as_bytes()));
            assert_eq!(
                contains_ignore_ascii_case(a.as_bytes(), b.as_bytes()),
                expected
            );
        }
    }
    assert!(contains_ignore_ascii_case(b"aaABa\xff", b"abA\xff"));
    assert!(!contains_ignore_ascii_case(b"x[a", b"{A"));
    for offset in 0..24 {
        let mut bytes = [b'X'; 32];
        bytes[offset..offset + 3].copy_from_slice(b"aB\xff");
        assert!(contains_ignore_ascii_case(&bytes, b"Ab\xff"));
        assert!(!contains_ignore_ascii_case(&bytes, b"Ab\xdf"));
    }
}
