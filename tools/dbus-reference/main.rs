#[cfg(feature = "allocations")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;
mod file_uri;
#[cfg(not(feature = "baseline"))]
mod native;
mod old;
mod service;
#[cfg(feature = "baseline")]
use old as native;

use dbus::{
    Message,
    arg::{Dict, PropMap, Variant},
};
use file_uri::path_from_uri;
use std::{fmt, hint::black_box, os::unix::ffi::OsStrExt, path::PathBuf};
include!("common.rs");
type Selection = Result<Option<PathBuf>, DialogError>;

fn signal() -> Message {
    Message::new_signal(
        "/request/legacy",
        "org.freedesktop.portal.Request",
        "Response",
    )
    .unwrap()
}
fn response(code: u32, uris: Option<Vec<String>>) -> Message {
    let mut props = PropMap::new();
    if let Some(uris) = uris {
        props.insert("uris".into(), Variant(Box::new(uris)));
    }
    signal().append2(code, props)
}
fn wire(mut msg: Message) -> Vec<u8> {
    msg.set_serial(7);
    let mut data = Vec::new();
    msg.marshal(|bytes| {
        data.extend_from_slice(bytes);
        Ok::<_, ()>(())
    })
    .unwrap();
    data
}
fn result(r: Selection) -> Result<Option<Vec<u8>>, String> {
    r.map(|p| p.map(|v| v.as_os_str().as_bytes().to_vec()))
        .map_err(|e| e.to_string())
}
fn replay(msg: Message, label: &str, n: usize) {
    let data = wire(msg);
    let old = old::decoder(&data);
    let new = native::decoder(&data);
    assert_eq!(result(old()), result(new()), "{label}");
    if n > 0 {
        compare(
            label,
            n,
            || {
                let _ = black_box(old());
            },
            || {
                let _ = black_box(new());
            },
        );
    }
}
fn private(title: &str, n: usize) {
    let a = result(old::portal_folder(title));
    let b = result(native::portal_folder(title));
    assert_eq!(a, b, "{title}");
    match title {
        "cancel" => assert_eq!(a, Ok(None)),
        "raw" => assert_eq!(a, Ok(Some(b"/tmp/\xff\n".to_vec()))),
        "error" | "exit" | "bad-path" | "no-path" | "malformed" | "remote" | "failed"
        | "multiple" => assert!(a.is_err()),
        _ => assert_eq!(a, Ok(Some(b"/tmp/Profile A".to_vec()))),
    }
    if n > 0 {
        compare(
            title,
            n,
            || {
                let _ = black_box(old::portal_folder(black_box(title)));
            },
            || {
                let _ = black_box(native::portal_folder(black_box(title)));
            },
        );
    }
}
fn check() {
    for s in [
        "success",
        "early",
        "unicast",
        "cancel",
        "failed",
        "raw",
        "remote",
        "error",
        "bad-path",
        "no-path",
        "malformed",
        "multiple",
        "exit",
        "",
        &"a".repeat(255),
        &"b".repeat(256),
        &"\u{e9}".repeat(2048),
    ] {
        private(s, 0);
    }
    for msg in [
        signal(),
        signal().append1(0u32),
        signal().append1("error"),
        signal().append1(1u8),
        signal().append1(1i16),
        signal().append1(1u16),
        signal().append1(1i32),
        signal().append1(1i64),
        signal().append1(1u64),
        signal().append1(1.0),
        signal().append1(true),
        signal().append1(dbus::Path::new("/x").unwrap()),
        signal().append1(Variant("x")),
        signal().append1((1u32, 2u32)),
        signal().append1(vec!["x"]),
        signal().append2(1u32, false),
    ] {
        replay(msg, "type", 0);
    }
    for code in [0, 1, 2, 3, u32::MAX] {
        let cases = [
            None,
            Some(vec![]),
            Some(vec!["file:///tmp/%ff".into()]),
            Some(vec!["file:///a".into(), "file:///b".into()]),
        ];
        for value in cases {
            replay(response(code, value), "count", 0);
        }
        replay(signal().append2(code, vec!["x"]), "wrong-array", 0);
        replay(
            signal().append2(code, Dict::new([("uris", Variant(4u32))])),
            "wrong-variant",
            0,
        );
        replay(
            signal().append2(code, Dict::new([("uris", Variant(vec![1u32]))])),
            "wrong-element",
            0,
        );
        replay(
            signal().append2(
                code,
                Dict::new([
                    ("uris", Variant(vec!["file:///a"])),
                    ("uris", Variant(vec!["file:///b"])),
                ]),
            ),
            "duplicate",
            0,
        );
        replay(
            signal().append2(code, Dict::new([("uris", "file:///tmp")])),
            "wrong-dict",
            0,
        );
        replay(signal().append3(code, PropMap::new(), 1u32), "trailing", 0);
    }
    for byte in 0..=255 {
        replay(
            response(0, Some(vec![format!("file:///a%{byte:02X}/b")])),
            "byte",
            0,
        );
    }
    println!("Passed 17 private portal calls and 322 message comparisons");
}
fn main() {
    let mode = std::env::args().nth(1).unwrap();
    if mode == "service" {
        return service::serve();
    }
    if std::env::args().nth(2).unwrap() == "check" {
        return check();
    }
    #[cfg(feature = "allocations")]
    println!("label,side,n,calls,bytes,reallocs,growth,live,peak");
    #[cfg(not(feature = "allocations"))]
    println!("label,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    if std::env::args().nth(2).unwrap() != "live" {
        replay_benchmarks();
    }
    for title in ["success", "early", "cancel", "error"] {
        private(title, 48);
    }
}

fn replay_benchmarks() {
    for (label, title) in [
        ("build", "Choose a profile folder"),
        ("long", &"a".repeat(1024)),
    ] {
        compare(
            label,
            2048,
            || old::build(black_box(title)),
            || native::build(black_box(title)),
        );
    }
    for (label, uri) in [
        ("local", "file:///tmp/Profile%20A"),
        ("raw", "file:///tmp/%FF%0A"),
        ("remote", "file://remote/tmp"),
    ] {
        replay(response(0, Some(vec![uri.into()])), label, 8192);
    }
    replay(response(0, None), "missing", 32768);
    replay(response(0, Some(vec![])), "empty", 8192);
    replay(
        response(0, Some(vec!["file:///a".into(), "file:///b".into()])),
        "multiple",
        8192,
    );
    replay(response(1, None), "cancelled", 32768);
    replay(response(2, None), "failed", 16384);
    replay(signal().append1("bad"), "malformed", 16384);
    let mut props = PropMap::new();
    for i in 0..32u32 {
        props.insert(format!("key{i}"), Variant(Box::new(i)));
    }
    props.insert(
        "uris".into(),
        Variant(Box::new(vec!["file:///tmp".to_string()])),
    );
    replay(signal().append2(0u32, props), "extra", 1024);
}
