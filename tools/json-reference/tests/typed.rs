//! Typed decoder differential coverage against the pinned Serde implementation.
#![cfg(feature = "native")]

use deadlib_serialize::json::{self, Decode, DecodeResult, Reader};
use serde::Deserialize;
use std::{collections::BTreeMap, fmt::Debug};

fn same<T: for<'a> Decode<'a> + serde::de::DeserializeOwned + PartialEq + Debug>(input: &[u8]) {
    match (
        serde_json::from_slice::<T>(input),
        json::decode_slice::<T>(input),
    ) {
        (Ok(a), Ok(b)) => assert_eq!(a, b, "{:?}", String::from_utf8_lossy(input)),
        (Err(a), Err(b)) => {
            assert_eq!(
                a.to_string(),
                b.to_string(),
                "{}: {:?}",
                std::any::type_name::<T>(),
                String::from_utf8_lossy(input)
            );
            assert_eq!(
                (a.line(), a.column(), a.is_data(), a.is_eof(), a.is_syntax()),
                (b.line(), b.column(), b.is_data(), b.is_eof(), b.is_syntax())
            );
        }
        (a, b) => panic!(
            "{} {:?}: reference {a:?}, native {b:?}",
            std::any::type_name::<T>(),
            String::from_utf8_lossy(input)
        ),
    }
}

#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Example {
    value: u16,
    flags: [bool; 2],
    items: Vec<String>,
    mode: Mode,
    maybe: Option<i32>,
}

deadlib_serialize::json_decode_default!(Example,"Example",{
    value=>"value", flags=>"flags", items=>"items", mode=>"mode", maybe=>"maybe",
});

#[derive(Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    Off,
    On,
    Auto,
}

impl<'a> Decode<'a> for Mode {
    fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
        reader.unit_enum(&["off", "on", "auto"], |name| match name {
            "off" => Some(Self::Off),
            "on" => Some(Self::On),
            "auto" => Some(Self::Auto),
            _ => None,
        })
    }
}

#[test]
fn typed_struct_defaults_and_errors() {
    for input in [
        "{}",
        "[]",
        "[4]",
        "[4,[true,false]]",
        "[4,[true,false],[\"a\"],\"on\",-2]",
        "[4,[true,false],[],\"on\",null,0]",
        r#"{"value":3,"flags":[true,false],"items":["caf\u00e9"],"mode":{"auto":null},"maybe":-2}"#,
        r#"{"\u0076alue":8,"mode":"off"}"#,
        r#"{"value":3,"\u0076alue":4}"#,
        r#"{"unknown":4}"#,
        r#"{"value":65536}"#,
        r#"{"value":-1}"#,
        r#"{"value":-0}"#,
        r#"{"value":2.0}"#,
        r#"{"flags":[true]}"#,
        r#"{"flags":[true,false,true]}"#,
        r#"{"mode":"bogus"}"#,
        r#"{"mode":{"off":false}}"#,
        r#"{"mode":{"off":null,"on":null}}"#,
        r#"{"mode":0}"#,
        r#"{"mode":{}}"#,
        r#"{"mode":[]}"#,
        r#"{"items":null}"#,
        r#"{"items":[2]}"#,
        "null",
        "true",
        "3",
        "\"x\"",
        "{",
        "{\"value\"",
        "{\"value\":",
        "{\"value\":0,",
        "{\"unknown\"",
        "[",
        "[0,",
        "[0,]",
    ] {
        same::<Example>(input.as_bytes());
    }
    for text in [
        r#"{"value":5,"flags":[false,true],"items":["日本語","a\n"],"mode":"auto","maybe":3}"#,
        r#"[5,[true,false],["a","\uD83C\uDF95"],{"on":null},null]"#,
    ] {
        for end in 0..=text.len() {
            same::<Example>(&text.as_bytes()[..end]);
        }
    }
}

#[test]
fn rejected_field_positions_include_reference_object_close() {
    for input in [
        r#"{"value":3,"value" :4}"#,
        r#"{"value":3,"value" 1}"#,
        r#"{"value":3,"value"}"#,
        "{\"value\":3,\"value\"  \r\n    }",
        "{\"value\":3,\"value\"  \r\n    ",
        r#"{"unknown" :4}"#,
        r#"{"unknown" 1}"#,
        r#"{"unknown"}"#,
        "{\"unknown\"  \r\n    }",
        "{\"unknown\"  \r\n    ",
    ] {
        same::<Example>(input.as_bytes());
    }
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(untagged)]
enum NumberOrText {
    Number(u64),
    Text(String),
}

impl<'de> Decode<'de> for NumberOrText {
    fn decode<const UTF8: bool>(reader: &mut Reader<'de, UTF8>) -> DecodeResult<Self> {
        match reader.read::<json::Value>()? {
            json::Value::Number(number) if number.as_u64().is_some() => {
                Ok(Self::Number(number.as_u64().unwrap()))
            }
            json::Value::String(text) => Ok(Self::Text(text)),
            _ => Err(reader.unpositioned_data_error(
                "data did not match any variant of untagged enum NumberOrText",
            )),
        }
    }
}

#[derive(Debug, Deserialize, PartialEq)]
struct UnionFixture {
    value: NumberOrText,
}

deadlib_serialize::json_decode_struct!(impl<'de> UnionFixture, "UnionFixture", {
    value: required => "value",
});

#[test]
fn union_errors_take_the_reference_visitor_position() {
    for input in ["true", "null", "{}", "[]", "1.0", "123", r#""text""#] {
        same::<NumberOrText>(input.as_bytes());
    }
    for input in [
        r#"{"value":true}"#,
        r#"{"value":true   }"#,
        r#"{"value":true  ,"unknown":1}"#,
        r#"{"value":true  ]"#,
        r#"{"value":[]}"#,
        r#"[true]"#,
        r#"[true  ]"#,
        r#"[true  , ]"#,
        r#"[true  , false]"#,
        r#"[true  }"#,
    ] {
        same::<UnionFixture>(input.as_bytes());
    }
}

#[test]
fn typed_single_byte_mutations_match_reference() {
    for input in [
        r#"{"value":65535,"flags":[true,false],"items":["a\n"],"mode":{"on":null},"maybe":-3}"#,
        r#"[7,[false,true],["a"],"auto",null]"#,
    ] {
        let mut bytes = input.as_bytes().to_vec();
        for i in 0..bytes.len() {
            let original = bytes[i];
            for replacement in [
                b' ', b'\n', b'0', b'-', b'.', b'e', b',', b':', b'}', b']', b'"', b'\\', b'n',
                b'x', 0, 0xff,
            ] {
                bytes[i] = replacement;
                same::<Example>(&bytes);
            }
            bytes[i] = original;
        }
    }
}

#[test]
fn typed_primitives_and_containers() {
    for input in [
        "0",
        "-0",
        "1",
        "-1",
        "255",
        "256",
        "65535",
        "65536",
        "-128",
        "-129",
        "127",
        "128",
        "9223372036854775807",
        "9223372036854775808",
        "-9223372036854775808",
        "18446744073709551615",
        "18446744073709551616",
        "1.0",
        "1e0",
        "-2.5",
        "null",
        "true",
        "[]",
        "{}",
        "\"9\"",
        "[",
        "{",
        "",
        "00",
        "1.",
        "1e309",
    ] {
        let b = input.as_bytes();
        same::<u8>(b);
        same::<i8>(b);
        same::<u16>(b);
        same::<i16>(b);
        same::<u32>(b);
        same::<i32>(b);
        same::<u64>(b);
        same::<i64>(b);
        same::<usize>(b);
        same::<isize>(b);
        same::<bool>(b);
        same::<String>(b);
        same::<Option<u16>>(b);
        same::<()>(b);
    }
    for input in [
        "[]", "[1]", "[1,2]", "[1,2,3]", "[1,2,]", "[1,]", "[1 2]", "[1,null]", "[1,256]", "[1,2,",
        "[", "null", "{}",
    ] {
        same::<Vec<u8>>(input.as_bytes());
        same::<[u8; 0]>(input.as_bytes());
        same::<[u8; 2]>(input.as_bytes());
    }
    for input in [
        r#"{"x":1,"x":2}"#,
        r#"{"x":null}"#,
        r#"{"a":2,"\u0061":3}"#,
        r#"{"a":1,}"#,
        "{}",
        "{1:2}",
        "[]",
        "null",
    ] {
        same::<BTreeMap<String, u8>>(input.as_bytes());
    }
}

#[test]
fn typed_float32_does_not_double_round() {
    let mut seed = 0xa598_e54b_0736_2ca1u64;
    for _ in 0..50_000 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let number = f32::from_bits(seed as u32);
        if number.is_finite() {
            let input = serde_json::to_string(&number).unwrap();
            let old: f32 = serde_json::from_str(&input).unwrap();
            let new: f32 = json::decode_str(&input).unwrap();
            assert_eq!(old.to_bits(), new.to_bits(), "{input}");
        }
    }
    for input in [
        "-0",
        "-0.0",
        "1.0000000596046447753906250000001",
        "1e-1000",
        "-1e-1000",
        "1e39",
        "1e309",
        "2.2250738585072014e-308",
        "null",
        "3.4028234663852886e38",
    ] {
        same::<f32>(input.as_bytes());
        same::<f64>(input.as_bytes());
        if let Ok(old) = serde_json::from_str::<f32>(input) {
            assert_eq!(
                old.to_bits(),
                json::decode_str::<f32>(input).unwrap().to_bits()
            );
        }
    }
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
struct Mixed {
    required: String,
    opt: Option<u16>,
    #[serde(default)]
    entries: Vec<u16>,
    #[serde(default)]
    flag: bool,
}

deadlib_serialize::json_decode_struct!(impl<'a> Mixed, "Mixed", {
    required: required => "required",
    opt: optional => "opt",
    entries: default => "entries",
    flag: default => "flag",
});

#[test]
fn typed_mixed_required_optional_default_schema() {
    for input in [
        r#"{"required":"x"}"#,
        r#"{"required":"x","opt":null,"unknown":{"foo":[1,2,3]}}"#,
        r#"{"required":"x","opt":1,"entries":[5,6],"flag":true}"#,
        r#"{"required":"x","opt":null,"opt":4}"#,
        r#"{"required":"x","entries":[],"entries":[]}"#,
        r#"{"required":"x","required":"y"}"#,
        r#"{"flag":false}"#,
        r#"{"required":null}"#,
        r#"["x",null]"#,
        r#"["x",null,[1]]"#,
        r#"["x",null,[1],true]"#,
        r#"["x"]"#,
        "[]",
        r#"["x",1,[],false,0]"#,
    ] {
        same::<Mixed>(input.as_bytes());
    }
}

#[test]
fn typed_paths_match_reference_across_stack_and_escape_boundaries() {
    use std::path::PathBuf;
    for text in [
        r#""C:\\Games\\Deadsync\\file.dat""#,
        r#""/opt/deadsync/file.dat""#,
        r#""C:\\a\\b\n\r\t\u00e9\uD83C\uDF95\/c\"d""#,
        r#""C:\\first\\part\q""#,
        r#""C:\\first\\part\uextr""#,
        "null",
        "1",
        "[]",
        "{}",
    ] {
        for end in 0..=text.len() {
            same::<PathBuf>(&text.as_bytes()[..end]);
        }
    }
    for length in [
        0, 1, 64, 127, 128, 240, 255, 256, 257, 512, 1020, 1023, 1024, 1025, 2048,
    ] {
        let path = format!("C:\\{}\\file\nname", "a".repeat(length));
        let bytes = serde_json::to_vec(&path).unwrap();
        same::<PathBuf>(&bytes);
        for end in [bytes.len() / 2, bytes.len() - 1, bytes.len()] {
            same::<PathBuf>(&bytes[..end]);
        }
    }
    for input in [
        b"\"C:\\\\a\\n\xff\"".as_slice(),
        b"\"C:\\\\a\xff\\q\"".as_slice(),
    ] {
        same::<PathBuf>(input);
    }
    let long = format!("C:\\{}end.txt", "Long Folder\\".repeat(240));
    let bytes = serde_json::to_vec(&long).unwrap();
    same::<PathBuf>(&bytes);
    for end in [1023, 1024, 1025, 2048, bytes.len() - 1] {
        same::<PathBuf>(&bytes[..end]);
    }
}
