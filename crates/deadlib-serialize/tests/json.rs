use deadlib_serialize::json::{self, Number, Value};

#[test]
fn values_keep_types_and_integer_precision() {
    let value = json::from_str(
        r#"{"u":18446744073709551615,"i":-9223372036854775808,"f":1.0,"z":-0,"n":null}"#,
    )
    .unwrap();
    assert_eq!(value["u"].as_u64(), Some(u64::MAX));
    assert_eq!(value["i"].as_i64(), Some(i64::MIN));
    assert_eq!(value["f"].as_i64(), None);
    assert!(value["z"].as_f64().unwrap().is_sign_negative());
    assert!(value["n"].is_null());
    assert!(value["unknown"].is_null());
    assert_eq!(
        json::to_string(&value),
        r#"{"f":1.0,"i":-9223372036854775808,"n":null,"u":18446744073709551615,"z":-0.0}"#
    );
    assert!(Number::from_f64(f64::NAN).is_none());
    assert!(Number::from_f64(f64::INFINITY).is_none());
    assert_eq!(Value::from(f64::NEG_INFINITY), Value::Null);
}

#[test]
fn objects_sorted_and_last_duplicate_wins() {
    let value = json::from_str(r#" { "z": 1, "a": [], "z": 2, "b": {} } "#).unwrap();
    assert_eq!(json::to_string(&value), r#"{"a":[],"b":{},"z":2}"#);
    assert_eq!(
        json::to_string_pretty(&value),
        "{\n  \"a\": [],\n  \"b\": {},\n  \"z\": 2\n}"
    );
    let mut out = String::from("prefix");
    json::append(&mut out, &value);
    assert_eq!(out, "prefix{\"a\":[],\"b\":{},\"z\":2}");
    let mut bytes = Vec::new();
    json::to_writer_pretty(&mut bytes, &value).unwrap();
    assert_eq!(bytes, json::to_vec_pretty(&value));
}

#[test]
fn escapes_and_utf8_are_exact() {
    let text = "\0\u{001f}\u{0008}\n\r\t\u{000c}\"\\/ café 日本語 🎵";
    let expected = r#""\u0000\u001f\b\n\r\t\f\"\\/ café 日本語 🎵""#;
    assert_eq!(json::to_string(&Value::from(text)), expected);
    assert_eq!(json::from_str(expected).unwrap().as_str(), Some(text));
    assert_eq!(
        json::from_str(r#""\uD83C\uDFB5""#).unwrap().as_str(),
        Some("🎵")
    );
    assert!(json::from_slice(&[b'"', 255, b'"']).is_err());
    assert!(json::from_str(r#""\uD800""#).is_err());
    assert!(json::from_str(r#""\uDC00""#).is_err());
    assert!(json::from_str("\"\u{001f}\"").is_err());
}

#[test]
fn strict_grammar_errors_and_nesting() {
    for (text, error) in [
        ("0. ", "invalid number at line 1 column 3"),
        ("00", "invalid number at line 1 column 2"),
        ("1e", "EOF while parsing a value at line 1 column 2"),
        ("[1,]", "trailing comma at line 1 column 4"),
        ("{\"a\":1,}", "trailing comma at line 1 column 8"),
        ("{}null", "trailing characters at line 1 column 3"),
        (
            "\"\n\"",
            "control character (\\u0000-\\u001F) found while parsing a string at line 2 column 0",
        ),
        ("1e309", "number out of range at line 1 column 5"),
    ] {
        assert_eq!(json::from_str(text).unwrap_err().to_string(), error);
    }
    let valid = "[".repeat(127) + "0" + &"]".repeat(127);
    assert!(json::from_str(&valid).is_ok());
    let invalid = "[".repeat(128) + "0" + &"]".repeat(128);
    assert!(
        json::from_str(&invalid)
            .unwrap_err()
            .to_string()
            .starts_with("recursion limit exceeded")
    );
}

#[test]
fn direct_typed_writer_preserves_field_order_and_pretty_nesting() {
    use json::{Encode, Writer};
    struct Example {
        values: [u16; 3],
        flags: [bool; 2],
        optional: Option<String>,
    }
    impl Encode for Example {
        fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
            writer.object(|object| {
                object.field("values", &self.values);
                object.field("flags", &self.flags);
                if let Some(text) = &self.optional {
                    object.field("optional", text);
                }
            });
        }
    }
    let example = Example {
        values: [1, 1000, 65535],
        flags: [true, false],
        optional: None,
    };
    assert_eq!(
        json::to_string(&example),
        r#"{"values":[1,1000,65535],"flags":[true,false]}"#
    );
    assert_eq!(
        json::to_string_pretty(&example),
        "{\n  \"values\": [\n    1,\n    1000,\n    65535\n  ],\n  \"flags\": [\n    true,\n    false\n  ]\n}"
    );
}

#[test]
fn typed_fixed_arrays_drop_initialized_values_on_failure() {
    use json::{Decode, DecodeResult, Reader};
    use std::cell::Cell;

    thread_local! {
        static DROPS: Cell<usize> = const { Cell::new(0) };
    }
    struct Probe;
    impl Drop for Probe {
        fn drop(&mut self) {
            DROPS.with(|count| count.set(count.get() + 1));
        }
    }
    impl<'a> Decode<'a> for Probe {
        fn decode<const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<Self> {
            reader.read::<bool>()?;
            Ok(Self)
        }
    }
    for (input, expected) in [
        ("[true,false,null]", 2),
        ("[true]", 1),
        ("[true,false,true,false]", 3),
    ] {
        DROPS.with(|count| count.set(0));
        assert!(json::decode_str::<[Probe; 3]>(input).is_err());
        assert_eq!(DROPS.with(Cell::get), expected);
    }
    DROPS.with(|count| count.set(0));
    let array = json::decode_str::<[Probe; 3]>("[true,false,true]").unwrap();
    assert_eq!(DROPS.with(Cell::get), 0);
    drop(array);
    assert_eq!(DROPS.with(Cell::get), 3);
}

#[test]
fn invalid_utf8_in_escaped_string_preserves_error_precedence() {
    let bytes = b"\"\xff\\n\"";
    let expected = "invalid unicode code point at line 1 column 3";
    assert_eq!(
        json::decode_slice::<String>(bytes).unwrap_err().to_string(),
        expected
    );
    assert_eq!(json::from_slice(bytes).unwrap_err().to_string(), expected);
    let invalid_escape = b"\"\xff\\q\"";
    assert_eq!(
        json::decode_slice::<String>(invalid_escape)
            .unwrap_err()
            .to_string(),
        "invalid escape at line 1 column 4"
    );
}

#[test]
fn typed_borrowing_and_ignored_values() {
    #[derive(Debug, PartialEq)]
    struct Borrowed<'a> {
        name: &'a str,
        value: Option<u16>,
    }

    deadlib_serialize::json_decode_struct!(impl<'a> Borrowed<'a>, "Borrowed", {
        name: required => "name",
        value: optional => "value",
    });

    // Unknown fields require no numeric or string representation, including
    // ignored nested data beyond the decoded-value recursion limit.
    let input = format!(
        r#"{{"name":"abc","ignored":{}1e999999{}}}"#,
        r#"[{"x":"#.repeat(170),
        "}]".repeat(170)
    );
    let result: Borrowed<'_> = json::decode_str(&input).unwrap();
    assert_eq!(
        result,
        Borrowed {
            name: "abc",
            value: None
        }
    );
    assert!(
        input
            .as_bytes()
            .as_ptr_range()
            .contains(&result.name.as_ptr())
    );
    assert!(json::decode_str::<Borrowed>(r#"{"name":"a\u0062c"}"#).is_err());
    assert!(json::decode_str::<Borrowed>(r#"{"name":"abc","ignored":[1,]}"#).is_err());
}

#[test]
fn fallible_writer_rolls_back_failed_fields_and_containers() {
    let pretty = json::try_to_vec_pretty(|writer| {
        writer.try_object(|object| {
            object.field_name(deadlib_serialize::json_field!("first"), &1);
            let failure =
                object.try_field_name(deadlib_serialize::json_field!("discarded"), |writer| {
                    writer.try_array(|array| {
                        array.element(&true);
                        array.try_element(|writer| {
                            writer.string("partial");
                            Err("invalid")
                        })
                    })
                });
            assert_eq!(failure, Err("invalid"));
            object.field_name(deadlib_serialize::json_field!("last"), &2);
            Ok::<_, &'static str>(())
        })
    })
    .unwrap();
    assert_eq!(pretty, b"{\n  \"first\": 1,\n  \"last\": 2\n}");
    let failed = json::try_to_vec(|writer| {
        writer.try_array(|array| {
            array.element(&1);
            array.try_element(|writer| {
                writer.string("partial");
                Err("invalid")
            })
        })
    });
    assert_eq!(failed, Err("invalid"));
}

#[test]
fn strict_mixed_struct_and_owned_map_keys() {
    use std::collections::HashMap;
    #[derive(Debug, PartialEq, Eq)]
    struct Required {
        name: String,
        labels: HashMap<String, String>,
    }
    deadlib_serialize::json_decode_struct!(deny_unknown impl<'a> Required, "Required", {
        name: required => "name",
        labels: default => "labels",
    });
    let value = json::decode_str::<Required>(r#"{"name":"a","labels":{"a":"one","\u0061":"two"}}"#)
        .unwrap();
    assert_eq!(value.labels["a"], "two");
    assert_eq!(json::to_string(&value.labels), r#"{"a":"two"}"#);
    assert_eq!(
        json::decode_str::<Required>(r#"{"name":"a","unknown":null}"#)
            .unwrap_err()
            .to_string(),
        "unknown field `unknown`, expected `name` or `labels` at line 1 column 21"
    );
    assert!(json::decode_str::<Required>("{}").is_err());
    assert_eq!(
        json::decode_str::<Required>(r#"["a"]"#)
            .unwrap()
            .labels
            .len(),
        0
    );
}

#[test]
fn custom_field_decoder_applies_only_to_present_values() {
    use json::{DecodeResult, Reader};
    #[derive(Debug, PartialEq, Eq)]
    struct Custom {
        value: u32,
    }
    fn scale<'a, const UTF8: bool>(reader: &mut Reader<'a, UTF8>) -> DecodeResult<u32> {
        Ok(reader
            .read::<Option<u16>>()?
            .map_or(1, |n| u32::from(n) * 2))
    }
    deadlib_serialize::json_decode_struct!(impl<'a> Custom, "Custom", {
        value: default => "value" with scale,
    });
    assert_eq!(json::decode_str::<Custom>("{}").unwrap().value, 0);
    assert_eq!(json::decode_str::<Custom>("[]").unwrap().value, 0);
    assert_eq!(json::decode_str::<Custom>("[21]").unwrap().value, 42);
    assert_eq!(
        json::decode_str::<Custom>(r#"{"value":null}"#)
            .unwrap()
            .value,
        1
    );
    assert!(json::decode_str::<Custom>(r#"{"value":"21"}"#).is_err());
}

#[test]
fn dense_float_array_preserves_json_spelling() {
    let values = [
        0.0,
        -0.0,
        0.5,
        -0.5,
        42.0,
        123456.5,
        f64::NAN,
        1.25,
        f64::INFINITY,
    ];
    assert_eq!(
        json::to_string(&values),
        "[0.0,-0.0,0.5,-0.5,42.0,123456.5,null,1.25,null]"
    );
    let half = [
        0.0,
        -0.0,
        1.5,
        10.0,
        100.0,
        1000.5,
        65_536.0,
        1_000_000_000.0,
        f64::NAN,
    ];
    assert_eq!(
        json::to_string(&half),
        "[0.0,-0.0,1.5,10.0,100.0,1000.5,65536.0,1000000000.0,null]"
    );
}

#[test]
fn typed_aliases_share_one_duplicate_slot() {
    #[derive(Debug, PartialEq, Eq)]
    struct Aliased {
        value: u32,
        legacy: Option<u32>,
    }
    deadlib_serialize::json_decode_struct!(deny_unknown impl<'a> Aliased, "Aliased", {
        value: required => "value" | "old_value",
        legacy: default => "legacy" | "old" | "older",
    });
    assert_eq!(
        json::decode_str::<Aliased>(r#"{"old_value":7,"older":8}"#).unwrap(),
        Aliased {
            value: 7,
            legacy: Some(8)
        }
    );
    assert!(json::decode_str::<Aliased>(r#"{"value":7,"old_value":8}"#).is_err());
    assert!(json::decode_str::<Aliased>(r#"{"value":7,"older":null,"old":null}"#).is_err());
    assert!(json::decode_str::<Aliased>(r#"{"value":7,"other":8}"#).is_err());
    assert_eq!(
        json::decode_str::<Aliased>("[7]").unwrap(),
        Aliased {
            value: 7,
            legacy: None
        }
    );
}

#[test]
fn fallible_append_preserves_reusable_output_on_error() {
    let mut output = String::from("prefix");
    let result = json::try_append(&mut output, |writer| {
        writer.string("partial");
        Err("failed")
    });
    assert_eq!(result, Err("failed"));
    assert_eq!(output, "prefix");
    json::try_append(&mut output, |writer| {
        writer.string("success");
        Ok::<(), ()>(())
    })
    .unwrap();
    assert_eq!(output, "prefix\"success\"");
}

#[test]
fn checked_projection_validates_and_preserves_strings() {
    #[derive(Debug)]
    struct Projected(Option<String>);
    impl<'a> json::Decode<'a> for Projected {
        fn decode<const UTF8: bool>(
            reader: &mut json::Reader<'a, UTF8>,
        ) -> json::DecodeResult<Self> {
            reader.project_string(str::to_owned).map(Self)
        }
    }
    #[derive(Debug)]
    struct Skipped;
    impl<'a> json::Decode<'a> for Skipped {
        fn decode<const UTF8: bool>(
            reader: &mut json::Reader<'a, UTF8>,
        ) -> json::DecodeResult<Self> {
            reader.skip_checked()?;
            Ok(Self)
        }
    }
    let mut samples = vec![
        br#""plain""#.to_vec(),
        br#""escaped \"quotes\" \\ and \/""#.to_vec(),
        br#""\ud83d\ude42\n\t""#.to_vec(),
        br#""\ud800""#.to_vec(),
        b"\"raw\x01control\"".to_vec(),
        b"\"bad\xffutf8\"".to_vec(),
        br#"[1,2,{"x":"\u1234"}]"#.to_vec(),
        b"1e9999".to_vec(),
        b"{}".to_vec(),
        b"null".to_vec(),
        b"\"unfinished\\".to_vec(),
    ];
    for size in [1019, 1023, 1024, 1025, 4096] {
        let text = format!("{}\\\"/path\t{}", "x".repeat(size), '\u{e9}');
        samples.push(json::to_vec(&text));
    }
    for raw in samples {
        let expected = json::from_slice(&raw);
        let projected = json::decode_slice::<Projected>(&raw);
        let skipped = json::decode_slice::<Skipped>(&raw);
        match expected {
            Ok(value) => {
                assert_eq!(projected.unwrap().0.as_deref(), value.as_str());
                assert!(skipped.is_ok());
                if let Some(text) = value.as_str() {
                    let path = json::decode_slice::<std::path::PathBuf>(&raw).unwrap();
                    assert_eq!(path, std::path::PathBuf::from(text));
                }
            }
            Err(error) => {
                assert_eq!(projected.unwrap_err().to_string(), error.to_string());
                assert_eq!(skipped.unwrap_err().to_string(), error.to_string());
            }
        }
    }
}

#[test]
fn speculative_decode_rewinds_input_and_container_depth() {
    #[derive(Debug)]
    struct Rows(Vec<u32>);
    impl<'a> json::Decode<'a> for Rows {
        fn decode<const UTF8: bool>(
            reader: &mut json::Reader<'a, UTF8>,
        ) -> json::DecodeResult<Self> {
            reader.sequence("a sequence", |array| {
                let mut result = Vec::new();
                while let Some(row) = array.next_element_with(|reader| {
                    if let Some(values) = reader.attempt(|reader| reader.read::<Vec<Vec<u32>>>()) {
                        Ok(values.into_iter().flatten().collect::<Vec<_>>())
                    } else {
                        reader.skip()?;
                        Ok(Vec::new())
                    }
                })? {
                    result.extend(row);
                }
                Ok(Self(result))
            })
        }
    }
    // The failed view entered two containers before rejecting the string. If
    // it failed to restore either cursor or depth, later values would fail.
    let input = format!(
        "[{},[[7,8]]]",
        std::iter::repeat_n(r#"[[1, "bad"]]"#, 160)
            .collect::<Vec<_>>()
            .join(",")
    );
    assert_eq!(json::decode_str::<Rows>(&input).unwrap().0, vec![7, 8]);
    assert!(json::decode_str::<Rows>(r#"[[["bad",]]],[[1]]]"#).is_err());
}

#[test]
fn short_unsigned_decoder_preserves_integer_semantics_and_errors() {
    #[derive(Debug, PartialEq, Eq)]
    struct Fast32(u32);
    impl<'a> json::Decode<'a> for Fast32 {
        fn decode<const UTF8: bool>(
            reader: &mut json::Reader<'a, UTF8>,
        ) -> json::DecodeResult<Self> {
            reader.read_u32().map(Self)
        }
    }
    #[derive(Debug, PartialEq, Eq)]
    struct Fast64(u64);
    impl<'a> json::Decode<'a> for Fast64 {
        fn decode<const UTF8: bool>(
            reader: &mut json::Reader<'a, UTF8>,
        ) -> json::DecodeResult<Self> {
            reader.read_u64().map(Self)
        }
    }
    let compare = |raw: &str| {
        let a = json::decode_str::<u32>(raw).map_err(|e| e.to_string());
        let b = json::decode_str::<Fast32>(raw)
            .map(|v| v.0)
            .map_err(|e| e.to_string());
        assert_eq!(a, b, "{raw:?}");
        let a = json::decode_str::<u64>(raw).map_err(|e| e.to_string());
        let b = json::decode_str::<Fast64>(raw)
            .map(|v| v.0)
            .map_err(|e| e.to_string());
        assert_eq!(a, b, "{raw:?}");
    };
    for raw in [
        "",
        "0",
        "00",
        "01",
        "-0",
        "-1",
        "1.0",
        "1e0",
        "12345678e1",
        "12345678.0",
        "123456789",
        "4294967295",
        "4294967296",
        "18446744073709551615",
        "18446744073709551616",
        "99999999",
        " 12345678 ",
        "12345678x",
        "null",
        "true",
        "\"1\"",
        "[]",
        "{}",
        "12345678,1",
    ] {
        compare(raw);
    }
    let mut n = 0x37fa_8173_u32;
    for _ in 0..50_000 {
        n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        compare(&(n % 100_000_000).to_string());
    }
    assert_eq!(
        json::decode_str::<Vec<Fast32>>("[0,9,20261017,12345678,4294967295]").unwrap(),
        vec![
            Fast32(0),
            Fast32(9),
            Fast32(20261017),
            Fast32(12345678),
            Fast32(u32::MAX)
        ]
    );
}

#[test]
fn unsigned_bool_maps_append_compact_and_pretty() {
    use deadlib_serialize::json::{self, Encode, Writer};
    use std::collections::HashMap;
    struct Map<'a>(&'a HashMap<u64, bool>);
    impl Encode for Map<'_> {
        fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
            writer.u64_bool_map(self.0);
        }
    }

    let values: HashMap<_, _> = [
        0,
        1,
        99,
        100,
        999,
        1000,
        9999,
        10000,
        99999,
        100000,
        u64::MAX,
    ]
    .into_iter()
    .map(|id| (id, id % 2 == 0))
    .collect();
    let expected = format!(
        "{{{}}}",
        values
            .iter()
            .map(|(id, v)| format!("\"{id}\":{v}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut text = "prefix:".to_owned();
    json::append(&mut text, &Map(&values));
    assert_eq!(text, format!("prefix:{expected}"));
    assert_eq!(json::to_string(&Map(&values)), expected);
    let pretty = json::to_string_pretty(&Map(&values));
    let string_keys: HashMap<String, bool> =
        values.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    assert_eq!(
        json::decode_str::<HashMap<String, bool>>(&pretty).unwrap(),
        string_keys
    );
    assert_eq!(json::to_string(&Map(&HashMap::new())), "{}");
    let mut scratch = vec![0xcc; 29 * values.len() + 1];
    assert_eq!(
        json::encode_u64_bool_map_into(&mut scratch, &values),
        Some(expected.as_str())
    );
    let mut short = [0xcc; 2];
    assert!(json::encode_u64_bool_map_into(&mut short, &values).is_none());
    assert_eq!(short, [0xcc; 2]);
    assert_eq!(
        json::encode_u64_bool_map_into(&mut short, &HashMap::<u64, bool>::new()),
        Some("{}")
    );
    assert_eq!(&short, b"{}");
}

#[test]
fn typed_pair_serializes_as_a_two_element_array() {
    use deadlib_serialize::json;
    let value = (24.488_208_770_752_f64, "Miss");
    assert_eq!(json::to_string(&value), r#"[24.488208770752,"Miss"]"#);
    assert_eq!(
        json::to_string_pretty(&value),
        "[\n  24.488208770752,\n  \"Miss\"\n]"
    );
    let mut output = "prefix:".to_owned();
    json::append_pretty(&mut output, &value);
    assert_eq!(output, "prefix:[\n  24.488208770752,\n  \"Miss\"\n]");
}

#[test]
fn pretty_string_object_into_uses_exact_capacity_and_rejects_escapes() {
    use deadlib_serialize::{json, json_field};
    let fields = [
        (json_field!("machineLabel"), Some("cab \u{00e9}")),
        (json_field!("clientVersion"), None),
        (json_field!("themeVersion"), Some("test")),
    ];
    let expected = "{\n  \"machineLabel\": \"cab \u{00e9}\",\n  \"themeVersion\": \"test\"\n}";
    let mut storage = [0; 256];
    for n in 0..expected.len() {
        assert!(json::encode_pretty_string_object_into(&mut storage[..n], &fields).is_none());
    }
    let result = json::encode_pretty_string_object_into(&mut storage[..expected.len()], &fields);
    assert_eq!(result, Some(expected.as_bytes()));
    assert_eq!(
        json::encode_pretty_string_object_into(&mut storage, &[(json_field!("omitted"), None)]),
        Some(b"{}".as_slice())
    );
    for text in ["\"quote", "\\backslash", "line\n", "tab\t", "\u{0}"] {
        assert!(
            json::encode_pretty_string_object_into(
                &mut storage,
                &[(json_field!("text"), Some(text))]
            )
            .is_none()
        );
    }
}

#[test]
fn compact_empty_struct_shortcut_matches_full_visitor() {
    #[derive(Debug, Default)]
    struct Fast {
        children: Vec<Fast>,
        name: Option<String>,
    }
    struct Ordinary {
        children: Vec<Ordinary>,
        name: Option<String>,
    }
    deadlib_serialize::json_decode_struct!(empty_object impl<'a> Fast, "Node", {
        children: default => "children",
        name: optional => "name",
    });
    deadlib_serialize::json_decode_struct!(impl<'a> Ordinary, "Node", {
        children: default => "children",
        name: optional => "name",
    });
    let compare = |input: &str| {
        let fast = json::decode_str::<Fast>(input)
            .map(|node| (node.children.len(), node.name))
            .map_err(|e| (e.to_string(), e.line(), e.column()));
        let ordinary = json::decode_str::<Ordinary>(input)
            .map(|node| (node.children.len(), node.name))
            .map_err(|e| (e.to_string(), e.line(), e.column()));
        assert_eq!(fast, ordinary, "{input}");
    };
    for input in [
        "{}",
        "  {} \n",
        "{ }",
        "{\r\n}",
        "{}{}",
        "{} trailing",
        "{",
        "[]",
        "[[],null]",
        r#"{"name":null,"name":"duplicate"}"#,
        r#"{"children":[{}, { }]}"#,
    ] {
        compare(input);
    }
    for n in [62, 63, 64, 65] {
        let nested = format!("{}{{}}{}", r#"{"children":["#.repeat(n), "]}".repeat(n));
        compare(&nested);
        // An outer list makes the compact object sit at the exact depth limit.
        let nested = format!("[{nested}]");
        let fast = json::decode_str::<Vec<Fast>>(&nested)
            .map(|nodes| nodes.len())
            .map_err(|e| e.to_string());
        let ordinary = json::decode_str::<Vec<Ordinary>>(&nested)
            .map(|nodes| nodes.len())
            .map_err(|e| e.to_string());
        assert_eq!(fast, ordinary);
    }
}

#[test]
fn in_place_struct_decodes_nested_options_aliases_and_positional_defaults() {
    #[derive(Debug, Default, PartialEq, Eq)]
    struct Item {
        name: String,
        values: Vec<u32>,
    }
    #[derive(Debug, Default, PartialEq, Eq)]
    struct Parent {
        item: Option<Item>,
        sequence: Vec<Item>,
        count: u32,
    }
    use deadlib_serialize::json::{DecodeResult, Reader};
    fn read_count<const UTF8: bool>(r: &mut Reader<'_, UTF8>) -> DecodeResult<u32> {
        r.read_u32()
    }
    deadlib_serialize::json_decode_struct!(in_place impl<'a> Item, "Item", {
        name: default => "name" | "alias",
        values: default => "values",
    });
    deadlib_serialize::json_decode_struct!(in_place impl<'a> Parent, "Parent", {
        item: optional => "item",
        sequence: default => "sequence",
        count: default => "count" with read_count,
    });
    assert_eq!(json::decode_str::<Parent>("{}").unwrap(), Parent::default());
    assert_eq!(
        json::decode_str::<Parent>(r#"{"item":null,"unknown":{},"count":0}"#).unwrap(),
        Parent::default()
    );
    assert_eq!(
        json::decode_str::<Parent>(r#"{"item":{}}"#).unwrap().item,
        Some(Item::default())
    );
    let expected = Parent {
        item: Some(Item {
            name: "X".into(),
            values: vec![1, 2],
        }),
        sequence: vec![Item::default()],
        count: 42,
    };
    assert_eq!(
        json::decode_str::<Parent>(
            r#"{"item":{"alias":"X","values":[1,2]},"sequence":[{}],"count":42}"#
        )
        .unwrap(),
        expected
    );
    assert_eq!(
        json::decode_str::<Parent>(r#"[["X",[1,2]],[{}],42]"#).unwrap(),
        expected
    );
    for input in [
        r#"{"item":{"name":"x","alias":"y"}}"#,
        r#"{"item":null,"item":{}}"#,
        r#"{"count":1,"count":2}"#,
        r#"{"item":{"values":[1,false]}}"#,
        "[]",
        "{} trailing",
    ] {
        assert!(json::decode_str::<Parent>(input).is_err(), "{input}");
    }
}

#[test]
fn packed_long_escape_preserves_ascii_and_utf8_at_chunk_boundaries() {
    fn reference(text: &str) -> String {
        use std::fmt::Write as _;
        let mut result = String::from("\"");
        for ch in text.chars() {
            match ch {
                '"' => result.push_str("\\\""),
                '\\' => result.push_str("\\\\"),
                '\n' => result.push_str("\\n"),
                '\r' => result.push_str("\\r"),
                '\t' => result.push_str("\\t"),
                '\u{8}' => result.push_str("\\b"),
                '\u{c}' => result.push_str("\\f"),
                ch if ch <= '\u{1f}' => write!(&mut result, "\\u{:04x}", ch as u32).unwrap(),
                ch => result.push(ch),
            }
        }
        result.push('"');
        result
    }
    let controls = (0..=31).map(|c| char::from(c as u8)).collect::<String>();
    for n in (240..=272).chain(496..=528) {
        for unicode in ["é", "音", "🎵"] {
            let text = format!(
                "\"\"\\{}{unicode}{}\\{}",
                "a".repeat(n),
                controls,
                "a\"🎵".repeat(160)
            );
            let expected = reference(&text);
            for prefix_len in [0, 1, 15, 16, 255] {
                let prefix = "p".repeat(prefix_len);
                let mut out = prefix.clone();
                json::append_string(&mut out, &text);
                assert_eq!(out, prefix + &expected);
                assert_eq!(
                    json::from_str(&out[prefix_len..]).unwrap().as_str(),
                    Some(text.as_str())
                );
            }
        }
    }
    for text in [
        controls.repeat(512),
        format!(
            "{}{}{}",
            controls.repeat(16),
            "a".repeat(16384),
            controls.repeat(16)
        ),
        format!("\"{}", "a".repeat(16384)),
        format!("{}\n", "🎵".repeat(4096)),
    ] {
        assert_eq!(json::to_string(&text), reference(&text));
    }
}

#[test]
fn cow_strings_borrow_plain_utf8_and_own_escaped_values() {
    use std::borrow::Cow;
    let input = "\"hello \u{00e9} \u{1f3b5}\"";
    let plain = json::decode_str::<Cow<'_, str>>(input).unwrap();
    assert!(matches!(plain, Cow::Borrowed(_)));
    assert_eq!(plain.as_ptr(), input.as_bytes()[1..].as_ptr());
    let escaped = json::decode_str::<Cow<'_, str>>(r#""hello \u00e9 \uD83C\uDFB5""#).unwrap();
    assert!(matches!(escaped, Cow::Owned(_)));
    assert_eq!(plain, escaped);
    assert_eq!(
        json::decode_str::<Option<Cow<'_, str>>>("null").unwrap(),
        None
    );
    for input in [
        "",
        "null",
        "123",
        "true",
        "{}",
        "[]",
        "\"",
        r#""\uD800""#,
        r#""\q""#,
        r#""foo" trailing"#,
    ] {
        assert_eq!(
            json::decode_str::<Cow<'_, str>>(input)
                .map(Cow::into_owned)
                .map_err(|e| e.to_string()),
            json::decode_str::<String>(input).map_err(|e| e.to_string())
        );
    }
}
