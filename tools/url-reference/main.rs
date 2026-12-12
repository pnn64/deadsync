#[cfg(feature = "allocations")]
mod allocations;
#[cfg(feature = "allocations")]
use allocations::compare;
#[cfg(not(feature = "allocations"))]
mod cycles;
#[cfg(not(feature = "allocations"))]
use cycles::compare;
use std::{fmt, hint::black_box, os::unix::ffi::OsStrExt, path::PathBuf};
include!("reference.rs");

#[cfg(not(feature = "baseline"))]
mod file_uri;
#[cfg(not(feature = "baseline"))]
use file_uri::path_from_uri as native;
#[cfg(feature = "baseline")]
use path_from_uri as native;

// Path equality skips some separators and dot components. Compare the bytes.
fn result(r: Result<PathBuf, DialogError>) -> Result<Vec<u8>, String> {
    r.map(|p| p.as_os_str().as_bytes().to_vec())
        .map_err(|e| e.0)
}

fn check() {
    let mut total = 0;
    let mut different = 0;
    let mut test = |s: &str| {
        let old = result(path_from_uri(s));
        let new = result(native(s));
        total += 1;
        if old != new {
            different += 1;
            if different <= 15 {
                eprintln!("{s:?}  {old:?} vs {new:?}");
            }
        }
    };
    for scheme in [
        "file", "fIlE", "ftp", "http", "https", "ws", "wss", "custom", "z+2", "data", "1", "",
        "fil\te",
    ] {
        for host in [
            "",
            "localhost",
            "LOCALHOST",
            "%6cocalhost",
            "LocalHost.",
            "localhost:",
            "localhost:8080",
            "xn--",
            "xn--bcher-kva",
            "b\u{fc}cher",
            "\u{4f8b}\u{3048}.\u{30c6}\u{30b9}\u{30c8}",
            "\u{ff2c}\u{ff4f}\u{ff43}\u{ff41}\u{ff4c}\u{ff48}\u{ff4f}\u{ff53}\u{ff54}",
            "local\u{ad}host",
            "bad host",
            "x^y",
            "n%2fo",
            "user@localhost",
            "a:b@localhost:80",
            "local\tHost",
            "remote",
            "127.0.0.1",
            "0x7f.1",
            "08",
            "foo.1",
            "[::1]",
            "[bad]",
            "[::1]:12",
            "[::",
            "::1",
            "%00",
            "%FF",
            "%",
            "C:",
            "D|",
            "x:\\",
            "@",
            "@a",
            ":90",
            "abc:65536",
            "@a:0",
            "a:+1",
        ] {
            for path in [
                "", "/", "/x", "/a/../", "/c:/file", "/x?", "/x#frag", "?q", "\\x", "//a", "/%00",
                "/%2e%2e",
            ] {
                test(&format!("{scheme}://{host}{path}"));
            }
        }
    }
    let parts = [
        "", "a", "b", ".", "..", "%2E", "%2e.", "%2E%2e", ".%2e", ".%2ea", "%00", "%2F", "A%2Fb",
        "a:", "z|", "C%3A", "%FF", "\\", "\t", "\u{5317}", "%", "a\\b", "...", "%252E", "a b",
    ];
    for prefix in [
        "file:///",
        "file:",
        "file:/",
        "file://localhost/",
        "file:////",
        "custom:/",
        "https://localhost/",
    ] {
        for a in parts {
            for b in parts {
                for c in parts {
                    test(&format!("{prefix}{a}/{b}/{c}"));
                }
            }
        }
    }
    // Find every non-ASCII scalar the reference maps to part of "localhost"
    // or removes. Sentinels keep even an ignored scalar in a nonempty label.
    for c in (128..=0x10ffff).filter_map(char::from_u32) {
        if let Ok(url::Host::Domain(host)) = url::Host::parse(&format!("x{c}z"))
            && let Some(part) = host.strip_prefix('x').and_then(|s| s.strip_suffix('z'))
        {
            for (at, _) in "localhost".match_indices(part) {
                let (a, b) = "localhost".split_at(at);
                test(&format!("file://{a}{c}{}/folder", &b[part.len()..]));
            }
        }
    }
    for value in 0..=255 {
        test(&format!("file:///a%{value:02x}b/%{value:02X}"));
        test(&format!("file:///a%{value:02x}b/../ok"));
        test(&format!("file://%{value:02x}localhost/path"));
    }
    for c in 0u8..=127 {
        for prefix in [
            "file://",
            "file://localhost/",
            "file:///tmp/",
            "https://",
            "custom://",
        ] {
            test(&format!("{prefix}a{}b/x", char::from(c)));
        }
    }
    for input in [
        "custom:/C|\\]%2F_/..",
        "file:/a:\t../b",
        "file://:@/",
        "custom://:@/",
        "file:////foo",
        "file:///../z|",
        "file:///tmp/a:/../b",
        "file://loca\\lhost/tmp",
        "file://localho\u{fb06}/music",
        "file://lo\u{3388}host/music",
        "file://\u{ad}/x",
        "file://xn--localhost-/x",
        "file://%6Cocalhos%74/path",
        "file://foo.invalid/dir?",
        "file://[::ffff:127.0.0.1]/x",
        "file://0xffffffff/",
        "file://localhost./",
        "file://host:42/x",
        "file:///x%2Fy/%2E%2e/end%252F",
        "file:///tmp/%F%23%FF%2f",
        "file:///foo%00/../bar",
    ] {
        test(input);
    }
    let mut seed = 0x9cb820e7u32;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % n
    };
    let prefixes = [
        "file:",
        "file:///",
        "file://",
        "file://localhost/",
        "http:",
        "custom:/",
        "custom://",
        "",
        " \tFiLe:\\",
        "file:/",
    ];
    let tokens = [
        "a",
        "/",
        "/",
        "\\",
        ".",
        "..",
        "%2E",
        "%2F",
        "%2e.",
        "%",
        "%00",
        "%ff",
        "a:",
        "C|",
        "?",
        "#",
        "\n",
        "\r",
        "\t",
        " ",
        "@",
        "0",
        "[",
        "]",
        ":",
        "-",
        "_",
        "x",
        "~",
        "|",
        "a1",
        "\u{e9}",
        "\u{1f3b5}",
        "\0",
    ];
    for _ in 0..1000000 {
        let mut s = prefixes[next(prefixes.len())].to_string();
        for _ in 0..next(16) {
            s.push_str(tokens[next(tokens.len())]);
        }
        test(&s);
    }
    eprintln!("{total} inputs, {different} mismatches");
    assert_eq!(different, 0);
}

fn main() {
    if std::env::args().nth(2).as_deref() == Some("check") {
        check();
        return;
    }
    #[cfg(feature = "allocations")]
    println!("label,side,n,calls,bytes,reallocs,growth,live,peak");
    #[cfg(not(feature = "allocations"))]
    println!("label,pair,n,old_cycles,new_cycles,old_ns,new_ns");
    let long = format!("file:///home/{}Songs", "Collection%20A/".repeat(128));
    for (name, input, n) in [
        ("root", "file:///", 32768),
        ("hidden", "file:///home/player/.local/share/deadsync", 16384),
        ("broken", "file:///tmp/%G0%25x%", 16384),
        ("local", "file:///home/player/StepMania/Songs", 16384),
        (
            "escaped",
            "file:///home/player/My%20Packs/Speed%23Mix%25",
            16384,
        ),
        ("localhost", "file://localhost/tmp/deadsync", 16384),
        (
            "unicode",
            "file:///home/\u{97f3}\u{697d}/\u{30d1}\u{30c3}\u{30af}/\u{1f3b5}",
            16384,
        ),
        ("raw", "file:///tmp/Player%20%FF%0A", 16384),
        ("dots", "file:///tmp/a/%2e/dir/%2E%2e/../Songs", 16384),
        ("long", &long, 512),
        ("remote", "file://example.org/music", 16384),
        ("query", "file:///home/test?mode=1", 16384),
        ("nul", "file:///tmp/%00", 16384),
        ("relative", "../tmp/Songs", 32768),
        ("invalid", "file://bad host/tmp", 16384),
    ] {
        assert_eq!(
            result(path_from_uri(input)),
            result(native(input)),
            "{input:?}"
        );
        compare(
            name,
            n,
            || {
                let _ = black_box(path_from_uri(black_box(input)));
            },
            || {
                let _ = black_box(native(black_box(input)));
            },
        );
    }
}
