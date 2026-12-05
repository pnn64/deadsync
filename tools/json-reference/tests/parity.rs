//! Differential regression tests against the previous JSON implementation.
//! The literal edge cases include vectors adapted from serde_json 1.0.154's
//! tests/test.rs (MIT OR Apache-2.0; see LICENSE-serde-json-MIT).
#![cfg(feature = "native")]

use deadlib_serialize::json as native;
use serde_json as reference;
use std::{fs, path::Path};

fn equal(old: &reference::Value, new: &native::Value) {
    use {native::Value as N, reference::Value as R};
    match (old, new) {
        (R::Null, N::Null) => (),
        (R::Bool(a), N::Bool(b)) => assert_eq!(a, b),
        (R::Number(a), N::Number(b)) => {
            assert_eq!(a.as_i64(), b.as_i64());
            assert_eq!(a.as_u64(), b.as_u64());
            assert_eq!(
                a.as_f64().map(f64::to_bits),
                b.as_f64().map(f64::to_bits),
                "{a}, {b}"
            );
            assert_eq!(a.is_f64(), b.is_f64());
        }
        (R::String(a), N::String(b)) => assert_eq!(a, b),
        (R::Array(a), N::Array(b)) => {
            assert_eq!(a.len(), b.len());
            for (a, b) in a.iter().zip(b) {
                equal(a, b);
            }
        }
        (R::Object(a), N::Object(b)) => {
            assert_eq!(a.len(), b.len());
            for ((ka, a), (kb, b)) in a.iter().zip(b) {
                assert_eq!(ka, kb);
                equal(a, b);
            }
        }
        _ => panic!("value kinds differ: {old:?}, {new:?}"),
    }
}

fn text_equal(a: &str, b: &str) {
    if a != b {
        let at = a
            .bytes()
            .zip(b.bytes())
            .position(|(a, b)| a != b)
            .unwrap_or(a.len().min(b.len()));
        let context = |s: &str| {
            String::from_utf8_lossy(
                &s.as_bytes()[at.saturating_sub(20).min(s.len())..(at + 40).min(s.len())],
            )
            .into_owned()
        };
        panic!(
            "encoding differs at {at}: old {:?}, native {:?}; lengths {} and {}",
            context(a),
            context(b),
            a.len(),
            b.len()
        );
    }
}

fn same(input: &[u8], pretty: bool) {
    match (
        reference::from_slice::<reference::Value>(input),
        native::from_slice(input),
    ) {
        (Ok(old), Ok(new)) => {
            equal(&old, &new);
            text_equal(
                &reference::to_string(&old).unwrap(),
                &native::to_string(&new),
            );
            if pretty {
                text_equal(
                    &reference::to_string_pretty(&old).unwrap(),
                    &native::to_string_pretty(&new),
                );
            }
            if let Ok(text) = std::str::from_utf8(input) {
                assert_eq!(native::from_str(text).unwrap(), new);
            }
        }
        (Err(old), Err(new)) => {
            assert_eq!(
                old.to_string(),
                new.to_string(),
                "input {:?}",
                String::from_utf8_lossy(input)
            );
            assert_eq!(old.line(), new.line());
            assert_eq!(old.column(), new.column());
            assert_eq!(old.is_eof(), new.is_eof());
        }
        (old, new) => panic!(
            "acceptance differs for input {:?}: {:?} / {:?}",
            String::from_utf8_lossy(input),
            old.err(),
            new.err()
        ),
    }
}

#[test]
fn reference_value_and_syntax_vectors() {
    for input in [
        "null",
        "true",
        " false ",
        "0",
        "-0",
        "-0.0",
        "-0e2",
        "-1e-400",
        "3.0",
        "3.1",
        "-1.5",
        "0.5",
        "-9223372036854775808",
        "9223372036854775807",
        "18446744073709551615",
        "18446744073709551616",
        "-9223372036854775809",
        "9007199254740993",
        "1.7976931348623157e+308",
        "2.220446049250313e-16",
        "5e-324",
        "2.2250738585072014e-308",
        "1.0e-300",
        "0e99999999999",
        "-1e-99999999999",
        r#"""#,
        r#""foo""#,
        r#""\"\\\/\b\f\n\r\t""#,
        r#""\u12ab\uAB12\uD83C\uDF95""#,
        r#""café ✨ 日本語""#,
        "[]",
        "[ ]",
        "[true,null,-0.0, 1, \"text\"]",
        "[[3], [1, 2]]",
        "{}",
        r#"{"a":3,"b":4}"#,
        r#"{"a":{"b":3,"c":4},"a":false}"#,
        "",
        " ",
        "n",
        "nul",
        "nulla",
        "t",
        "truz",
        "f",
        "faz",
        "truea",
        "falsea",
        "+",
        ".",
        "-",
        "00",
        "0x80",
        ".0",
        "0.",
        "1.",
        "1.a",
        "1.e1",
        "1e",
        "1e+",
        "1a",
        "100e777777777777777777777777777",
        "-100e777777777777777777777777777",
        "1e309",
        "\"",
        "\"lol",
        "\"lol\"a",
        "\"\\uD83C\\uFFFF\"",
        "\"\n\"",
        "\"\x1f\"",
        "\"\\q\"",
        "\"\\u003\"",
        "\"\\uD800\"",
        "\"\\uDC00\"",
        "\"\\uD800\\x\"",
        "[",
        "[ ",
        "[1",
        "[1,",
        "[1,]",
        "[1 2]",
        "[]a",
        "{",
        "{ ",
        "{1",
        "{ \"a\"",
        "{\"a\"",
        "{\"a\" ",
        "{\"a\" 1",
        "{\"a\":",
        "{\"a\":1",
        "{\"a\":1 1",
        "{\"a\":1,",
        "{\"a\":1,}",
        "{}a",
        "\n{\n  \"a\":\n  }",
        "[\n1,\n]",
        "\u{feff}null",
        "\t\r\nnull\r\t",
    ] {
        same(input.as_bytes(), true);
    }
    for input in [
        &[b'"', 159, 146, 150, b'"'][..],
        &[b'"', b'\\', b'n', 159, 146, 150, b'"'],
        &[b'"', b'\\', b'u', 48, 48, 51],
        &[b'"', b'\\', b'u', 250, 48, 51, 48, b'"'],
        &[b'"', b'\\', b'u', 48, 250, 51, 48, b'"'],
        &[b'"', b'\\', b'u', 48, 48, 250, 48, b'"'],
        &[b'"', b'\\', b'u', 48, 48, 51, 250, b'"'],
        &[255],
    ] {
        same(input, true);
    }
    for depth in [126, 127, 128, 129] {
        same(
            ("[".repeat(depth) + "0" + &"]".repeat(depth)).as_bytes(),
            true,
        );
    }
}

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn finite_float_encoding_and_decimal_roundtrip() {
    let mut state = 0x5e2a_82e5_118c_1281;
    for f in [
        0.0_f64,
        -0.0,
        f64::MIN_POSITIVE,
        f64::MIN,
        f64::MAX,
        f64::EPSILON,
        1e-6,
        1e-5,
        1e15,
        1e16,
    ] {
        text_equal(
            &reference::to_string(&f).unwrap(),
            &native::to_string(&native::Value::from(f)),
        );
    }
    for _ in 0..100_000 {
        let f = f64::from_bits(next(&mut state));
        if !f.is_finite() {
            continue;
        }
        let old = reference::to_string(&f).unwrap();
        let new = native::to_string(&native::Value::from(f));
        text_equal(&old, &new);
        let parsed = native::from_str(&old).unwrap().as_f64().unwrap();
        assert_eq!(parsed.to_bits(), f.to_bits(), "{old}");
    }
    for _ in 0..100_000 {
        let significand = next(&mut state) % (1_u64 << 53);
        let exp = (next(&mut state) % 680) as i32 - 340;
        let s = format!("{significand}e{exp}");
        same(s.as_bytes(), false);
    }
}

#[test]
fn unicode_and_escape_roundtrips() {
    let controls: String = (0..=127).map(|c| char::from(c as u8)).collect();
    for s in [
        controls,
        "🎵\n日本語\t🕹 café \"\\".repeat(20),
        "x".repeat(2048),
        "".to_owned(),
    ] {
        let expected = reference::to_string(&s).unwrap();
        text_equal(&expected, &native::to_string(&native::Value::from(s)));
        same(expected.as_bytes(), true);
    }
}

#[test]
fn every_prefix_of_reference_documents_has_matching_diagnostics() {
    for text in [
        r#"{"a":[null,false,true,2.5e-10,-0,"\uD83C\uDF95"],"b":{"foo":"bar\n\t"}}"#,
        r#" [ "über 🎵 café", 18446744073709551615, "\u0000\u12ab" ] "#,
        "{\n  \"x\": {\n    \"a\": [1, 2, 3]\n  }\n}",
    ] {
        for end in 0..=text.len() {
            same(&text.as_bytes()[..end], false);
        }
    }
}

#[test]
fn typed_writer_matches_all_small_integers_booleans_and_float32() {
    let numbers: Vec<u16> = (0..=u16::MAX).collect();
    text_equal(
        &reference::to_string(&numbers).unwrap(),
        &native::to_string(&numbers),
    );
    for len in [0, 1, 2, 15, 16, 31, 32, 33, 63, 64, 65, 1024] {
        let numbers = &numbers[..len];
        let booleans: Vec<_> = (0..len).map(|i| i % 3 == 0).collect();
        text_equal(
            &reference::to_string(numbers).unwrap(),
            &native::to_string(numbers),
        );
        text_equal(
            &reference::to_string_pretty(numbers).unwrap(),
            &native::to_string_pretty(numbers),
        );
        text_equal(
            &reference::to_string(&booleans).unwrap(),
            &native::to_string(&booleans),
        );
        text_equal(
            &reference::to_string_pretty(&booleans).unwrap(),
            &native::to_string_pretty(&booleans),
        );
    }
    let mut state = 0x19cd_7134_710f_23ad;
    for _ in 0..100_000 {
        let x = f32::from_bits(next(&mut state) as u32);
        text_equal(&reference::to_string(&x).unwrap(), &native::to_string(&x));
    }
    let floats = [f32::NAN, f32::INFINITY, -0.0, 1.25, f32::MIN, f32::MAX];
    text_equal(
        &reference::to_string(&floats).unwrap(),
        &native::to_string(&floats),
    );
}

#[test]
fn retained_fixture_corpus() {
    fn check(dir: &Path, count: &mut usize) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                check(&path, count);
            } else if path.extension().is_some_and(|ext| ext == "json") {
                let bytes = fs::read(&path).unwrap();
                // Fixtures include captures deliberately saved with bad data.
                // Compare the result for each, not just the accepted files.
                let old = reference::from_slice::<reference::Value>(&bytes);
                let new = native::from_slice(&bytes);
                match (old, new) {
                    (Ok(old), Ok(new)) => {
                        equal(&old, &new);
                        text_equal(
                            &reference::to_string(&old).unwrap(),
                            &native::to_string(&new),
                        );
                    }
                    (Err(old), Err(new)) => {
                        assert_eq!(old.to_string(), new.to_string(), "{}", path.display())
                    }
                    (old, new) => panic!("{}: {:?} / {:?}", path.display(), old.err(), new.err()),
                }
                *count += 1;
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut count = 0;
    for path in [
        "tests/fixtures",
        "crates/deadsync-noteskin/tests/fixtures",
        "crates/deadlib-lua/tests/fixtures",
    ] {
        check(&root.join(path), &mut count);
    }
    assert!(count > 2500);
    eprintln!("matched {count} retained JSON fixtures");
}
