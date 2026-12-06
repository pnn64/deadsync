//! Strict noteskin pack schemas and actor command-map JSON against pinned Serde.
#![cfg(feature = "native")]

#[path = "../../../crates/deadsync-noteskin/src/pack/wire.rs"]
mod native;
mod old {
    use serde::{Deserialize, Serialize};
    /// A versioned, self-described collection of customizable noteskins.
    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    pub struct Manifest {
        pub schema: u32,
        pub id: String,
        pub version: String,
        pub source: String,
        pub skins: Vec<Skin>,
    }

    /// A base noteskin with named choices and a compact preview atlas.
    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    pub struct Skin {
        pub id: String,
        pub base: String,
        pub preview: String,
        pub options: Vec<Choice>,
    }

    /// One replacement set for one visual part.
    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    pub struct Choice {
        pub slot: String,
        pub id: String,
        pub label: String,
        pub cell: u16,
        pub files: Vec<FileSwap>,
        #[serde(default)]
        pub metrics: Vec<MetricSwap>,
    }

    /// A base-relative filename replaced by a pack-relative source file.
    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    pub struct FileSwap {
        pub target: String,
        pub source: String,
    }

    /// A metric applied before noteskin compilation.
    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    pub struct MetricSwap {
        pub section: String,
        pub key: String,
        pub value: String,
    }
}

use deadlib_serialize::json;
use std::collections::HashMap;

fn same_error(a: serde_json::Error, b: json::DecodeError, input: &[u8]) {
    assert_eq!(
        a.to_string(),
        b.to_string(),
        "{:?}",
        String::from_utf8_lossy(input)
    );
    assert_eq!(
        (a.line(), a.column(), a.is_data(), a.is_eof(), a.is_syntax()),
        (b.line(), b.column(), b.is_data(), b.is_eof(), b.is_syntax())
    );
}
fn same(input: &[u8]) {
    match (
        serde_json::from_slice::<old::Manifest>(input),
        json::decode_slice::<native::Manifest>(input),
    ) {
        (Ok(a), Ok(b)) => {
            assert_eq!(serde_json::to_vec(&a).unwrap(), json::to_vec(&b));
            assert_eq!(
                serde_json::to_vec_pretty(&a).unwrap(),
                json::to_vec_pretty(&b)
            );
        }
        (Err(a), Err(b)) => same_error(a, b, input),
        (a, b) => panic!(
            "{:?}: reference {a:?}, native {b:?}",
            String::from_utf8_lossy(input)
        ),
    }
}

#[test]
fn strict_pack_manifest_wire_format() {
    let fixture = include_bytes!("fixtures/pack-manifest.json");
    same(fixture);
    for end in 0..fixture.len() {
        same(&fixture[..end]);
    }
    let compact =
        serde_json::to_vec(&serde_json::from_slice::<old::Manifest>(fixture).unwrap()).unwrap();
    let mut bytes = compact.clone();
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
    for input in [
        r#"{"schema":1,"id":"sample","version":"1","source":"fixture","skins":[]}"#,
        r#"[1,"sample","1","fixture",[]]"#,
        r#"{"schema":1,"id":"sample","version":"1","source":"fixture","skins":[],"unknown":0}"#,
        r#"{"schema":1,"schema":1}"#,
        r#"{"schema":0}"#,
        r#"{"\u0073chema":1,"id":"sample","version":"1","source":"fixture","skins":[]}"#,
        r#"[1,"sample","1","fixture",[["id","base","preview",[["arrows","x","Label",0,[]]]]]]"#,
        r#"[1,"sample","1","fixture",[["id","base","preview",[["arrows","x","Label",0,[],[["section","key","value"]]]]]]"#,
        r#"[1,"sample","1","fixture",[["id","base","preview",[["arrows","x","Label",65536,[]]]]]]"#,
        r#"[1,"sample","1","fixture",[["id","base","preview",[{"slot":"arrows","id":"x","label":"L","cell":0,"files":[{"target":"a","source":"b","extra":true}]}]]]]"#,
        r#"[1,"sample","1","fixture",[["id","base","preview",[{"slot":"arrows","id":"x","label":"L","cell":0,"files":[],"metrics":null}]]]]"#,
        "{}",
        "[]",
        "null",
        r#"{"unknown""#,
    ] {
        same(input.as_bytes());
    }
}

#[test]
fn command_map_wire_order_duplicates_and_diagnostics() {
    type Parents = Vec<HashMap<String, String>>;
    for text in [
        "[]",
        "[{}]",
        r#"[{"initcommand":"diffusealpha,0","w1command":"diffusealpha,1"}]"#,
        r#"[{"initcommand":"text,\"a\";diffusealpha,1","\u00771command":"sleep,0.3","w1command":"sleep,0.4"},{"x":"\u00e9\uD83C\uDF95"}]"#,
        r#"[{"a":"a","a":"b","\u0061":"c"}]"#,
        r#"[{"a":null}]"#,
        r#"[{"a":[] }]"#,
        r#"[{"a":true}]"#,
        r#"[{"a":1}]"#,
        "[null]",
        "{}",
        "null",
        r#"[{"a":"b",}]"#,
    ] {
        for end in 0..=text.len() {
            let bytes = &text.as_bytes()[..end];
            match (
                serde_json::from_slice::<Parents>(bytes),
                json::decode_slice::<Parents>(bytes),
            ) {
                (Ok(a), Ok(b)) => {
                    assert_eq!(a, b);
                    // Both writers must preserve the native map's own
                    // iteration order, including escaped keys and values.
                    assert_eq!(serde_json::to_vec(&a).unwrap(), json::to_vec(&a));
                    assert_eq!(
                        serde_json::to_vec_pretty(&a).unwrap(),
                        json::to_vec_pretty(&a)
                    );
                    assert_eq!(serde_json::to_vec(&b).unwrap(), json::to_vec(&b));
                }
                (Err(a), Err(b)) => same_error(a, b, bytes),
                (a, b) => panic!(
                    "{:?}: reference {a:?}, native {b:?}",
                    String::from_utf8_lossy(bytes)
                ),
            }
        }
    }
}
