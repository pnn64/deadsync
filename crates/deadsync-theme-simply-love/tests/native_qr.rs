use deadlib_image::qr::{QrCode, QrCodeEcc};
use qrcodegen as reference;

const LEVELS: [(QrCodeEcc, reference::QrCodeEcc); 4] = [
    (QrCodeEcc::Low, reference::QrCodeEcc::Low),
    (QrCodeEcc::Medium, reference::QrCodeEcc::Medium),
    (QrCodeEcc::Quartile, reference::QrCodeEcc::Quartile),
    (QrCodeEcc::High, reference::QrCodeEcc::High),
];

fn compare(a: &QrCode, b: &reference::QrCode) {
    assert_eq!(a.size(), b.size());
    assert_eq!(a.version(), b.version().value());
    assert_eq!(a.mask(), b.mask().value());
    let expected_ecc = LEVELS
        .iter()
        .find(|(_, level)| *level == b.error_correction_level())
        .unwrap()
        .0;
    assert_eq!(a.error_correction_level(), expected_ecc);
    let size = a.size();
    for y in 0..size {
        let mut runs = vec![false; size as usize];
        let mut last = -1;
        for (start, end) in a.dark_runs(y) {
            assert!(start > last && start < end && end <= size);
            runs[start as usize..end as usize].fill(true);
            last = end;
        }
        for x in 0..size {
            let expected = b.get_module(x, y);
            assert_eq!(
                a.get_module(x, y),
                expected,
                "v{} mask{} at {x},{y}",
                a.version(),
                a.mask()
            );
            assert_eq!(runs[x as usize], expected, "dark runs at {x},{y}");
        }
    }
    assert!(!a.get_module(-1, 0));
    assert!(!a.get_module(0, -1));
    assert!(!a.get_module(size, 0));
    assert!(!a.get_module(0, size));
    assert!(a.dark_runs(size).next().is_none());
}

fn compare_text(text: &str, level: usize) -> Option<(u8, u8)> {
    let (native, old) = LEVELS[level];
    match (
        QrCode::encode_text(text, native),
        reference::QrCode::encode_text(text, old),
    ) {
        (Ok(a), Ok(b)) => {
            compare(&a, &b);
            Some((a.version(), a.mask()))
        }
        (Err(a), Err(b)) => {
            assert_eq!(a.to_string(), b.to_string());
            None
        }
        (a, b) => panic!(
            "success/error mismatch on {} bytes: native={:?}, reference success={}",
            text.len(),
            a,
            b.is_ok()
        ),
    }
}

#[test]
fn every_version_and_error_correction_level_matches_every_module() {
    let mut masks = 0u16;
    let mut rng = 0x845abcdeu32;
    for (level, capacities) in BYTE_CAPACITY.iter().enumerate() {
        for version in 1..=40 {
            // Smallest byte payload that requires this version, followed by
            // its capacity boundary on versions where the count field changes.
            let min = if version == 1 {
                1
            } else {
                capacities[version - 2] + 1
            };
            let mut text = String::with_capacity(min);
            for _ in 0..min {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                text.push(char::from(b'a' + (rng % 26) as u8));
            }
            let (actual, mask) = compare_text(&text, level).unwrap();
            assert_eq!(actual, version as u8);
            masks |= 1 << mask;
            if matches!(version, 1 | 9 | 10 | 26 | 27 | 32 | 40) {
                assert_eq!(
                    compare_text(&"x".repeat(capacities[version - 1]), level)
                        .unwrap()
                        .0,
                    version as u8
                );
            }
        }
        assert!(compare_text(&"x".repeat(capacities[39] + 1), level).is_none());
    }
    assert_eq!(masks, 0xff);
}

#[test]
fn numeric_alphanumeric_utf8_and_empty_segments_match_reference() {
    let fixtures = [
        "",
        " ",
        "00000000001111111111",
        "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:",
        "hello world!",
        "https://example.com/device?code=ABCD-EFGH",
        "https://www.groovestats.com/QR/deadbeef/T1dGaHbIcJdKeLfM10H11T12R13T14M15T16G1H2I3J4K5L6/F0R96C1V3",
        "https://example.com/\u{65e5}\u{672c}\u{8a9e}/\u{a1}Se\u{f1}orita!/\u{3c0}/\u{1f600}",
        "hello\0world",
    ];
    for level in 0..4 {
        for fixture in fixtures {
            compare_text(fixture, level).unwrap();
        }
        for length in [
            1, 2, 3, 4, 5, 6, 17, 18, 19, 127, 128, 129, 254, 255, 256, 511, 512, 513, 1023, 1024,
            1025, 2047, 2048, 2049, 4095, 4096, 4097, 7089, 7090, 8192, 16384, 65536,
        ] {
            compare_text(&"0".repeat(length), level);
            compare_text(&"A".repeat(length), level);
            if length > 4097 {
                compare_text(&"a".repeat(length), level);
            }
        }
    }
}

#[test]
fn binary_and_short_random_text_match_reference() {
    let mut state = 0x2bba79f1u32;
    for length in [
        0, 1, 2, 3, 7, 15, 16, 31, 32, 63, 64, 127, 128, 255, 256, 1023, 1273,
    ] {
        let bytes = (0..length)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect::<Vec<_>>();
        for (native, old) in LEVELS {
            let a = QrCode::encode_binary(&bytes, native).unwrap();
            let b = reference::QrCode::encode_binary(&bytes, old).unwrap();
            compare(&a, &b);
        }
    }
    for n in 1..=80 {
        let text = (0..n)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                char::from(b' ' + (state % 95) as u8)
            })
            .collect::<String>();
        compare_text(&text, n % 4).unwrap();
    }
}

// Model 2 byte-mode character capacities for versions 1 through 40.
const BYTE_CAPACITY: [[usize; 40]; 4] = [
    [
        17, 32, 53, 78, 106, 134, 154, 192, 230, 271, 321, 367, 425, 458, 520, 586, 644, 718, 792,
        858, 929, 1003, 1091, 1171, 1273, 1367, 1465, 1528, 1628, 1732, 1840, 1952, 2068, 2188,
        2303, 2431, 2563, 2699, 2809, 2953,
    ],
    [
        14, 26, 42, 62, 84, 106, 122, 152, 180, 213, 251, 287, 331, 362, 412, 450, 504, 560, 624,
        666, 711, 779, 857, 911, 997, 1059, 1125, 1190, 1264, 1370, 1452, 1538, 1628, 1722, 1809,
        1911, 1989, 2099, 2213, 2331,
    ],
    [
        11, 20, 32, 46, 60, 74, 86, 108, 130, 151, 177, 203, 241, 258, 292, 322, 364, 394, 442,
        482, 509, 565, 611, 661, 715, 751, 805, 868, 908, 982, 1030, 1112, 1168, 1228, 1283, 1351,
        1423, 1499, 1579, 1663,
    ],
    [
        7, 14, 24, 34, 44, 58, 64, 84, 98, 119, 137, 155, 177, 194, 220, 250, 280, 310, 338, 382,
        403, 439, 461, 511, 535, 593, 625, 658, 698, 742, 790, 842, 898, 958, 983, 1051, 1093,
        1139, 1219, 1273,
    ],
];
