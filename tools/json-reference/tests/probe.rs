//! FFprobe's actual native metadata schema versus the pre-migration Serde schema.
#![cfg(feature = "native")]

#[path = "../../../crates/deadlib-video/src/probe_json.rs"]
mod native;
mod old {
    use serde::Deserialize;
    #[derive(Deserialize, Debug, PartialEq, Eq)]
    pub struct ProbeOutput<'a> {
        #[serde(borrow)]
        pub streams: Vec<ProbeStream<'a>>,
        #[serde(borrow)]
        pub format: Option<ProbeFormat<'a>>,
    }

    #[derive(Deserialize, Debug, PartialEq, Eq)]
    pub struct ProbeStream<'a> {
        pub width: Option<u32>,
        pub height: Option<u32>,
        #[serde(borrow)]
        pub avg_frame_rate: Option<&'a str>,
        #[serde(borrow)]
        pub r_frame_rate: Option<&'a str>,
        #[serde(borrow)]
        pub duration: Option<&'a str>,
        #[serde(borrow)]
        pub color_space: Option<&'a str>,
        #[serde(borrow)]
        pub color_range: Option<&'a str>,
    }

    #[derive(Deserialize, Debug, PartialEq, Eq)]
    pub struct ProbeFormat<'a> {
        #[serde(borrow)]
        pub duration: Option<&'a str>,
    }
}

fn same(input: &[u8]) {
    let reference = serde_json::from_slice::<old::ProbeOutput<'_>>(input);
    let candidate = deadlib_serialize::json::decode_slice::<native::ProbeOutput<'_>>(input);
    match (reference, candidate) {
        (Ok(a), Ok(b)) => {
            assert_eq!(format!("{a:?}"), format!("{b:?}"));
            for stream in &b.streams {
                for value in [
                    stream.avg_frame_rate,
                    stream.r_frame_rate,
                    stream.duration,
                    stream.color_space,
                    stream.color_range,
                ]
                .into_iter()
                .flatten()
                {
                    assert!(input.as_ptr_range().contains(&value.as_ptr()));
                }
            }
            if let Some(value) = b.format.and_then(|format| format.duration) {
                assert!(input.as_ptr_range().contains(&value.as_ptr()));
            }
        }
        (Err(a), Err(b)) => {
            assert_eq!(
                a.to_string(),
                b.to_string(),
                "{:?}",
                String::from_utf8_lossy(input)
            );
            assert_eq!(
                (a.line(), a.column(), a.is_syntax(), a.is_eof(), a.is_data()),
                (b.line(), b.column(), b.is_syntax(), b.is_eof(), b.is_data())
            );
        }
        (a, b) => panic!(
            "{:?}: reference {a:?}, native {b:?}",
            String::from_utf8_lossy(input)
        ),
    }
}

#[test]
fn probe_schema_and_borrowed_fields() {
    for text in [
        r#"{"streams":[]}"#,
        r#"{"streams":[{}]}"#,
        r#"{"streams":[{"width":480,"height":360,"duration":"1.5","color_range":"tv"}],"format":{}}"#,
        r#"[[],null]"#,
        r#"[[]]"#,
        r#"[[[null,1,null,null,"1.5",null,null]],["2.0"]]"#,
        r#"{"streams":[[]]}"#,
        r#"{"streams":[[1,null]]}"#,
        r#"{"streams":[],"format":[]}"#,
        r#"{"streams":[{"width":null,"height":0}]}"#,
        r#"{"streams":[{"width":-1}]}"#,
        r#"{"streams":[{"avg_frame_rate":"60/1"}]}"#,
        r#"{"streams":[{"avg_frame_rate":"60\/1"}]}"#,
        r#"{"streams":[{"color_range":"t\u0076"}]}"#,
        r#"{"streams":[{"duration":2}]}"#,
        r#"{"streams":[{"duration":{}}]}"#,
        r#"{"streams":[{"duration":null,"duration":"1"}]}"#,
        r#"{"streams":[],"streams":[]}"#,
        r#"{"format":null}"#,
        r#"{}"#,
        r#"{"\u0073treams":[],"ignored":1}"#,
        r#"{"streams":[],"unknown":{"nested":[1,true,{"x":null}]}}"#,
        "null",
        "[",
        "{",
        r#"{"streams""#,
        r#"{"streams":[]"#,
    ] {
        same(text.as_bytes());
    }

    for data in [
        include_bytes!("fixtures/ffprobe-mpeg2.json").as_slice(),
        include_bytes!("fixtures/ffprobe-mp4.json").as_slice(),
    ] {
        same(data);
        for end in 0..data.len() {
            same(&data[..end]);
        }
        let mut bytes = data.to_vec();
        for i in 0..bytes.len() {
            let original = bytes[i];
            for replacement in [
                b'0', b'-', b'"', b'\\', b',', b':', b'}', b']', b' ', b'\n', 0, 0xff,
            ] {
                bytes[i] = replacement;
                same(&bytes);
            }
            bytes[i] = original;
        }
    }
}

#[test]
fn ignored_values_preserve_reference_semantics() {
    for value in [
        "1e99999999",
        "18446744073709551616000000000000000000000000",
        "-0",
        "1.1e-99999999",
        r#""\ud800""#,
        r#""\uZZZZ""#,
        r#""\q""#,
        r#"{"\udc00":"\ud800"}"#,
        "[]",
        "{}",
        "[[]]",
        r#"[{"a":[{"b":[]},1]},null]"#,
        "[1,]",
        r#"{"a":1,}"#,
        "[1 2]",
        r#"{"a" 1}"#,
        r#"{"a":1 "b":2}"#,
        "[",
        "{",
        "[1,",
        r#"{"a""#,
        r#"{"a":"#,
        "0.",
        "1e",
        "1e+",
        "-",
        "00",
        "1eX",
        "trux",
        "n",
    ] {
        let text = format!(r#"{{"streams":[],"ignored":{value}}}"#);
        same(text.as_bytes());
        for end in 0..text.len() {
            same(&text.as_bytes()[..end]);
        }
    }
    let deep = format!(
        r#"{{"streams":[],"ignored":{}0{}}}"#,
        r#"[{"a":"#.repeat(300),
        "}]".repeat(300)
    );
    same(deep.as_bytes());
    for input in [
        b"{\"streams\":[],\"ignored\":\"\xff\"}".as_slice(),
        b"{\"streams\":[],\"\xff\":0}".as_slice(),
    ] {
        same(input);
    }
}
